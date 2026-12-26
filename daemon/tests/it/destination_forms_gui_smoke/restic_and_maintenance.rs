// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Restic install/source management, maintenance editor and status reset, untagged/foreign
//! cleanup, permanent Run Maintenance button, and USB plug-in scheduling & eject smoke tests.

use crate::common;
use common::daemon_rig::{DaemonRig, GuiSmokeRig};
use common::fakes::{FakeSetup, FakeUDisks2Filesystem, FakeUDisks2Handle, StdFakes};
use common::fixtures::{serve, trust};
use common::isolation::latest_variant;
use common::state_wait::wait_for_state;
use common::{
    SYSTEM_PROGRAMS_DIR, find_kestic_binary, run_isolated_test,
    run_isolated_test_with_system_programs,
};
use kestic_core::config::{AppConfig, save_config};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationKind, MaintenanceEntrySchedule, MaintenanceSchedule,
    ResticProvider, RunKind, RunStatus, Schedule, Source,
};
use kestic_core::restic::install::{app_managed_binary, kestic_data_dir};
use kestic_core::run::history::RunHistory;
use kestic_daemon::dbus_api::{BackendSecrets, KESTIC_BUS_NAME};
use kestic_test_support::config::load_config;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use kestic_test_support::password::strong_password;
use kestic_test_support::release_mock::{ReleaseFiles, Route, TestSigningKey, asset_path};
use kestic_test_support::tools::free_loopback_port;
use kestic_test_support::wait::wait_until_within;
use kestic_test_support::workspace::workspace_root;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;
use time::macros::datetime;

const RELEASE: &str = "0.99.0";

fn gui_fakes(on_battery: bool, known_networks: &[&str]) -> StdFakes {
    StdFakes::start_with(FakeSetup {
        on_battery,
        active_network: Some("HomeWifi"),
        known_networks,
        ..FakeSetup::default()
    })
}

struct SetOnDrop<'a>(&'a AtomicBool);

impl Drop for SetOnDrop<'_> {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

fn managed_restic() -> PathBuf {
    app_managed_binary(
        &kestic_data_dir(
            std::env::var_os("HOME").as_deref(),
            std::env::var_os("XDG_DATA_HOME").as_deref(),
        )
        .expect("data dir"),
    )
}

/// A daemon on the GUI's bus name with the restic source `source`; `None` keeps the default
/// configuration (system restic from `PATH`).
fn start_with_source(root: &Path, source: Option<ResticProvider>) -> DaemonRig {
    if let Some(restic_provider) = source {
        let (config_path, _) = common::daemon_rig::daemon_paths(root, "");
        fs::create_dir_all(config_path.parent().expect("cfg dir")).expect("cfg dir");
        let config = AppConfig {
            restic_provider,
            ..Default::default()
        };
        save_config(&config_path, &config).expect("save config");
    }
    DaemonRig::start_on(
        root,
        &latest_variant(),
        "",
        KESTIC_BUS_NAME,
        datetime!(2026-12-01 10:00:00 UTC),
        |o| {
            o.enable_monitors = false;
            o.enable_scheduler = false;
            o.set_restic_provider = false;
        },
    )
}

/// System restic 0.16.4 first in `PATH`, no app-managed restic, the default source.
fn start_with_old_system_restic(root: &Path) -> DaemonRig {
    kestic_test_support::release_mock::write_restic_0_16_4_stand_in(
        &root.join(SYSTEM_PROGRAMS_DIR).join("restic"),
    );
    let rig = start_with_source(root, None);
    let status = rig.daemon.client.get_state().expect("state").restic_status;
    assert!(!status.valid, "precondition: {status:?}");
    assert_eq!(status.found_version.as_deref(), Some("0.16.4"));
    rig
}

/// Runs `m5-restic-install-error` with a click on `button`, in English and German; each run
/// expects the text of its language.
fn run_install_error(root: &Path, button: &str, texts: [(&str, &str); 2]) {
    for (lang, expected) in texts {
        super::run_m5_gui_smoke_ephemeral(
            root,
            "m5-restic-install-error",
            "wide",
            lang,
            &[
                ("KESTIC_SMOKE_RESTIC_BUTTON", button),
                ("KESTIC_SMOKE_EXPECT_ERROR", expected),
            ],
        );
    }
}

/// Consolidated AC-M5-06-12 (b) and AC-M5-07-3 on one shared `start_with_old_system_restic`
/// daemon:
/// - AC-M5-06-12 (b): system restic 0.16.4 offers «Download restic…» in the blocking bar and
///   «Download restic» in settings without touching the release server.
/// - AC-M5-07-3: «Automatic» with 0.16.4 explains why 0.18.0 is needed and offers «Download restic».
#[test]
fn ac_m5_06_12_b_and_07_3_restic_download_offer_and_too_old() {
    run_isolated_test_with_system_programs(
        "ac_m5_06_12_b_and_07_3_restic_download_offer_and_too_old",
        "KESTIC_M5_GUI_RESTIC_OFFER_INNER",
        |root| {
            let key = TestSigningKey::generate("kestic-test-release");
            let mock = serve(&ReleaseFiles::signed(RELEASE, &key), &key, Vec::new());
            let rig = start_with_old_system_restic(root);

            let settings_shot = workspace_root()
                .join(super::m5_artifact(
                    "restic-download-offer-settings",
                    "wide",
                    "en",
                ))
                .to_string_lossy()
                .into_owned();
            super::run_m5_gui_smoke(
                root,
                "m5-restic-download-offer",
                "wide",
                "en",
                &super::m5_artifact("restic-download-offer", "wide", "en"),
                &[("KESTIC_SMOKE_SETTINGS_SHOT", &settings_shot)],
            );
            for (layout, lang) in [("wide", "de"), ("narrow", "en")] {
                let eph_settings_shot = if layout == "wide" {
                    let p = root.join(format!(
                        "ephemeral-shots/m5-restic-download-offer-settings-{layout}-{lang}.png"
                    ));
                    fs::create_dir_all(p.parent().expect("parent")).expect("mkdir ephemeral-shots");
                    p.to_string_lossy().into_owned()
                } else {
                    String::new()
                };
                super::run_m5_gui_smoke_ephemeral(
                    root,
                    "m5-restic-download-offer",
                    layout,
                    lang,
                    &[("KESTIC_SMOKE_SETTINGS_SHOT", &eph_settings_shot)],
                );
            }
            assert_eq!(
                mock.requests(),
                Vec::<String>::new(),
                "(a) no release access"
            );

            super::run_m5_gui_smoke(
                root,
                "m5-restic-too-old",
                "wide",
                "en",
                &super::m5_artifact("restic-too-old", "wide", "en"),
                &[],
            );
            super::run_m5_gui_smoke_ephemeral(root, "m5-restic-too-old", "wide", "de", &[]);
            assert!(
                !managed_restic().exists(),
                "(b) nothing downloaded before a click"
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M5-06-4 (a), GUI: `SHA256SUMS.asc` signed with another key; after «Download restic» the
/// settings show the message for an invalid signature (English and German) with the raw detail
/// under «Details»; no binary is placed.
#[test]
fn ac_m5_06_4_gui_signature_message() {
    run_isolated_test_with_system_programs(
        "ac_m5_06_4_gui_signature_message",
        "KESTIC_M5_GUI_RESTIC_SIGNATURE_INNER",
        |root| {
            let trusted = TestSigningKey::generate("kestic-test-release");
            let other = TestSigningKey::generate("kestic-other-key");
            let _mock = serve(&ReleaseFiles::signed(RELEASE, &other), &trusted, Vec::new());
            let rig = start_with_old_system_restic(root);
            run_install_error(
                root,
                "downloadResticButton",
                [
                    (
                        "en",
                        "The signature of the restic release is not valid. Nothing was installed.",
                    ),
                    (
                        "de",
                        "Die Signatur des restic-Release ist nicht gültig. Es wurde nichts installiert.",
                    ),
                ],
            );
            assert!(!managed_restic().exists(), "no binary placed");
            rig.daemon.stop();
        },
    );
}

/// AC-M5-06-5 (a), GUI: the app-managed restic 0.18.0 is the source and the archive does not
/// match `SHA256SUMS`; after «Update Now» the settings show the checksum message (English and
/// German); the binary and the source stay as they were.
#[test]
fn ac_m5_06_5_gui_checksum_message() {
    run_isolated_test(
        "ac_m5_06_5_gui_checksum_message",
        "KESTIC_M5_GUI_RESTIC_CHECKSUM_INNER",
        |root| {
            let binary = managed_restic();
            kestic_test_support::release_mock::write_restic_stand_in(&binary, "0.18.0");
            let before = fs::read(&binary).expect("binary");
            let key = TestSigningKey::generate("kestic-test-release");
            let mut files = ReleaseFiles::signed(RELEASE, &key);
            for arch in ["amd64", "arm64"] {
                *files
                    .assets
                    .get_mut(&files.archive_name(arch))
                    .expect("archive") = b"tampered".to_vec();
            }
            let _mock = serve(&files, &key, Vec::new());
            let source = ResticProvider::AppManaged;
            let rig = start_with_source(root, Some(source.clone()));
            run_install_error(
                root,
                "updateResticButton",
                [
                    (
                        "en",
                        "The downloaded restic does not match its checksum. Nothing was installed.",
                    ),
                    (
                        "de",
                        "Das heruntergeladene restic passt nicht zu seiner Prüfsumme. Es wurde nichts installiert.",
                    ),
                ],
            );
            assert_eq!(
                fs::read(&binary).expect("binary"),
                before,
                "binary unchanged"
            );
            let state = rig.daemon.client.get_state().expect("state");
            assert_eq!(state.config.restic_provider, source, "source unchanged");
            rig.daemon.stop();
        },
    );
}

/// AC-M5-06-6 (a), (b), GUI: the release server cannot be reached; after «Download restic»
/// the settings show (a) the network message (English and German), and (b) the restic source
/// is the same as before.
#[test]
fn ac_m5_06_6_gui_network_message() {
    run_isolated_test_with_system_programs(
        "ac_m5_06_6_gui_network_message",
        "KESTIC_M5_GUI_RESTIC_NETWORK_INNER",
        |root| {
            let key = TestSigningKey::generate("kestic-test-release");
            trust(&format!("http://127.0.0.1:{}", free_loopback_port()), &key);
            let rig = start_with_old_system_restic(root);
            let before = rig.daemon.client.get_state().expect("state").config;
            run_install_error(
                root,
                "downloadResticButton",
                [
                    (
                        "en",
                        "Could not download restic. Check the internet connection and try again.",
                    ),
                    (
                        "de",
                        "restic konnte nicht heruntergeladen werden. Prüfen Sie die Internetverbindung und versuchen Sie es erneut.",
                    ),
                ],
            );
            let after = rig.daemon.client.get_state().expect("state").config;
            // (b)
            assert_eq!(after.restic_provider, before.restic_provider);
            assert!(!managed_restic().exists(), "no binary placed");
            rig.daemon.stop();
        },
    );
}

/// Progress, cancel and result in the settings: the app-managed restic is the source but
/// missing. A stalled download shows its step, a progress bar and «Cancel»; the cancel ends it
/// without a binary (English and German). Then «Download restic…» in the blocking bar opens
/// the settings at «Download restic» without starting anything; after the click there the
/// release is installed while the settings are closed: the bar disappears and the settings
/// show the installed version.
#[test]
fn restic_install_gui_progress_cancel_and_result() {
    run_isolated_test(
        "restic_install_gui_progress_cancel_and_result",
        "KESTIC_M5_GUI_RESTIC_PROGRESS_INNER",
        |root| {
            let key = TestSigningKey::generate("kestic-test-release");
            let files = ReleaseFiles::signed(RELEASE, &key);
            let archive = asset_path(RELEASE, &files.archive_name("amd64"));
            let stalled = serve(&files, &key, vec![(archive, Route::StallAfterHeaders)]);
            let rig = start_with_source(root, Some(ResticProvider::AppManaged));
            for lang in ["en", "de"] {
                super::run_m5_gui_smoke(
                    root,
                    "m5-restic-install-cancel",
                    "wide",
                    lang,
                    &super::m5_artifact("restic-install-progress", "wide", lang),
                    &[],
                );
            }
            assert!(!managed_restic().exists(), "no binary after the cancel");
            drop(stalled);

            let _mock = serve(&files, &key, Vec::new());
            super::run_m5_gui_smoke(
                root,
                "m5-restic-install-result",
                "wide",
                "en",
                &super::m5_artifact("restic-install-result", "wide", "en"),
                &[("KESTIC_SMOKE_RELEASE", RELEASE)],
            );
            assert!(managed_restic().exists(), "the binary is installed");
            rig.daemon.stop();
        },
    );
}

/// The system restic of this isolated test (first in `PATH`).
fn system_restic(root: &Path) -> PathBuf {
    root.join(SYSTEM_PROGRAMS_DIR).join("restic")
}

/// Installs the app-managed restic stand-in `version`.
fn install_managed(version: &str) -> PathBuf {
    let binary = managed_restic();
    kestic_test_support::release_mock::replace_restic_stand_in(&binary, version)
}

/// AC-M5-07-4 (GUI smoke): system restic 0.18.1 and app-managed 0.19.1 under «Automatic»; the
/// restic section shows (a) both versions, (b) source, version in use and program in rows of
/// their own, and (c) «recommended: 0.20.0»; AC-M5-07-5 (d) no switch hint, only the offer to
/// delete. The source dialog checks «Automatic» only and keeps a choice across a new status.
/// Screenshots in English and German.
#[test]
fn ac_m5_07_4_gui_rows_and_both_versions() {
    run_isolated_test_with_system_programs(
        "ac_m5_07_4_gui_rows_and_both_versions",
        "KESTIC_M5_GUI_RESTIC_VERSIONS_INNER",
        |root| {
            let system = system_restic(root);
            kestic_test_support::release_mock::replace_restic_stand_in(&system, "0.18.1");
            install_managed("0.19.1");
            let rig = start_with_source(root, None);
            let status = rig.daemon.client.get_state().expect("state").restic_status;
            let system_path = system.to_string_lossy().into_owned();
            assert_eq!(
                status.binary_path.as_deref(),
                Some(system_path.as_str()),
                "precondition: {status:?}"
            );
            for lang in ["en", "de"] {
                super::run_m5_gui_smoke(
                    root,
                    "m5-restic-versions",
                    "wide",
                    lang,
                    &super::m5_artifact("restic-versions", "wide", lang),
                    &[("KESTIC_SMOKE_SYSTEM_RESTIC", &system_path)],
                );
            }
            let state = rig.daemon.client.get_state().expect("state");
            assert_eq!(
                state.config.restic_provider,
                ResticProvider::Automatic,
                "the dialog changed nothing without «Apply»"
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M5-07-5 (GUI smoke): «Managed by Kestic» chosen, the system restic stand-in is replaced
/// 0.16.4 → 0.18.1 and Kestic checks the versions again; (a) the settings show «System restic is
/// now recent enough – switch?», (b) its action «Automatic» switches to the system restic, (c)
/// «Delete» removes the app-managed restic, and (d) with «Automatic» on the system restic only
/// the deletion is offered (the C++ scenario checks each). English and German.
#[test]
fn ac_m5_07_5_gui_switch_to_automatic_and_delete() {
    run_isolated_test_with_system_programs(
        "ac_m5_07_5_gui_switch_to_automatic_and_delete",
        "KESTIC_M5_GUI_RESTIC_SWITCH_INNER",
        |root| {
            let system = system_restic(root);
            kestic_test_support::release_mock::replace_restic_0_16_4_stand_in(&system);
            let managed = install_managed("0.19.1");
            let rig = start_with_source(root, Some(ResticProvider::AppManaged));
            let client = &rig.daemon.client;
            assert!(
                !client
                    .get_state()
                    .expect("state")
                    .restic_status
                    .offer_switch_to_system,
                "precondition: 0.16.4 is not enough"
            );
            // The system restic is updated; Kestic checks the versions again after 60 s.
            kestic_test_support::release_mock::replace_restic_stand_in(&system, "0.18.1");
            rig.clock.advance(std::time::Duration::from_secs(61));
            client.check_availability(false).expect("CheckAvailability");
            let system_path = system.to_string_lossy().into_owned();
            for lang in ["en", "de"] {
                if lang == "de" {
                    install_managed("0.19.1");
                    client
                        .set_restic_provider(&ResticProvider::AppManaged)
                        .expect("back to «Managed by Kestic»");
                }
                let status = client.get_state().expect("state").restic_status;
                assert!(status.offer_switch_to_system, "precondition: {status:?}");
                super::run_m5_gui_smoke(
                    root,
                    "m5-restic-switch",
                    "wide",
                    lang,
                    &super::m5_artifact("restic-switch", "wide", lang),
                    &[("KESTIC_SMOKE_SYSTEM_RESTIC", &system_path)],
                );
                let state = client.get_state().expect("state");
                // (b)
                assert_eq!(state.config.restic_provider, ResticProvider::Automatic);
                assert_eq!(
                    state.restic_status.binary_path.as_deref(),
                    Some(system_path.as_str())
                );
                // (c)
                assert!(!managed.exists(), "(c) the app-managed restic is deleted");
                assert_eq!(state.restic_status.app_managed, None);
            }
            rig.daemon.stop();
        },
    );
}

/// AC-M5-07-5 (c), refused: the folder of the app-managed restic cannot be written, so «Delete»
/// fails; the settings show the reason, keep the offer, and the binary stays.
#[test]
fn ac_m5_07_5_gui_refused_delete_keeps_the_binary() {
    use std::os::unix::fs::PermissionsExt;
    run_isolated_test_with_system_programs(
        "ac_m5_07_5_gui_refused_delete_keeps_the_binary",
        "KESTIC_M5_GUI_RESTIC_DELETE_REFUSED_INNER",
        |root| {
            let system = system_restic(root);
            kestic_test_support::release_mock::replace_restic_stand_in(&system, "0.18.1");
            let managed = install_managed("0.19.1");
            let before = fs::read(&managed).expect("binary");
            let rig = start_with_source(root, Some(ResticProvider::AppManaged));
            let dir = managed.parent().expect("data dir").to_path_buf();
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).expect("read-only");
            super::run_m5_gui_smoke_ephemeral(
                root,
                "m5-restic-switch",
                "wide",
                "en",
                &[
                    ("KESTIC_SMOKE_SYSTEM_RESTIC", &system.to_string_lossy()),
                    ("KESTIC_SMOKE_EXPECT_REMOVE_FAILURE", "1"),
                ],
            );
            fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).expect("writable");
            assert_eq!(fs::read(&managed).expect("binary"), before, "binary kept");
            rig.daemon.stop();
        },
    );
}

/// «Managed by Kestic» chosen in the source dialog while it is not installed: «Apply» downloads
/// and checks it first and switches the source only after the installation succeeded.
#[test]
fn restic_source_dialog_downloads_then_switches() {
    run_isolated_test_with_system_programs(
        "restic_source_dialog_downloads_then_switches",
        "KESTIC_M5_GUI_RESTIC_SOURCE_DOWNLOAD_INNER",
        |root| {
            kestic_test_support::release_mock::replace_restic_stand_in(
                &system_restic(root),
                "0.18.1",
            );
            let key = TestSigningKey::generate("kestic-test-release");
            let _mock = serve(&ReleaseFiles::signed(RELEASE, &key), &key, Vec::new());
            let rig = start_with_source(root, None);
            super::run_m5_gui_smoke_ephemeral(root, "m5-restic-source-download", "wide", "en", &[]);
            let state = rig.daemon.client.get_state().expect("state");
            assert_eq!(state.config.restic_provider, ResticProvider::AppManaged);
            assert_eq!(
                state.restic_status.version.as_deref(),
                Some(RELEASE),
                "the downloaded restic is in use"
            );
            rig.daemon.stop();
        },
    );
}

/// #151 (GUI smoke): starting from «System» with no app-managed restic installed, choosing
/// «Managed by Kestic» in `resticSourceDialog` starts a gated download and arms `PendingSwitch`;
/// choosing «Automatic» while the download is still running cancels `PendingSwitch`, so after
/// the download completes the source remains «Automatic» on the system restic.
#[test]
fn m5_07_gui_choose_automatic_while_install_runs_keeps_automatic() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Condvar, Mutex};
    use std::time::Duration;

    run_isolated_test_with_system_programs(
        "m5_07_gui_choose_automatic_while_install_runs_keeps_automatic",
        "KESTIC_M5_GUI_RESTIC_151_INNER",
        |root| {
            let system = system_restic(root);
            kestic_test_support::release_mock::replace_restic_stand_in(&system, "0.18.1");
            let system_path = system.to_string_lossy().into_owned();
            let key = TestSigningKey::generate("kestic-test-release");
            let files = ReleaseFiles::signed(RELEASE, &key);
            let gate = Arc::new((Mutex::new(false), Condvar::new()));
            let mut routes = Vec::new();
            for arch in ["amd64", "arm64"] {
                let archive_name = files.archive_name(arch);
                let archive_bytes = files.assets[&archive_name].clone();
                routes.push((
                    asset_path(RELEASE, &archive_name),
                    Route::WaitThenBody(archive_bytes, Arc::clone(&gate)),
                ));
            }
            let _mock = serve(&files, &key, routes);
            let rig = start_with_source(root, Some(ResticProvider::System));

            let gate_file = root.join("release-151.go");
            let stop_watcher = Arc::new(AtomicBool::new(false));
            let watcher_stop = Arc::clone(&stop_watcher);
            let watcher_gate = Arc::clone(&gate);
            let watcher_file = gate_file.clone();
            let watcher_client = rig.daemon.client.clone();
            let watcher = std::thread::spawn(move || {
                while !watcher_stop.load(Ordering::SeqCst) {
                    if watcher_file.exists() {
                        let ready = watcher_client.get_state().is_ok_and(|s| {
                            s.restic_status.install_id.is_some()
                                && s.config.restic_provider == ResticProvider::Automatic
                        });
                        if ready {
                            let (lock, cvar) = &*watcher_gate;
                            *lock.lock().expect("lock gate") = true;
                            cvar.notify_all();
                            return;
                        }
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            });

            let gate_path = gate_file.to_string_lossy().into_owned();
            super::run_m5_gui_smoke_ephemeral(
                root,
                "m5-restic-source-keep-automatic",
                "wide",
                "en",
                &[
                    ("KESTIC_SMOKE_RELEASE_GATE", &gate_path),
                    ("KESTIC_SMOKE_SYSTEM_RESTIC", &system_path),
                ],
            );

            stop_watcher.store(true, Ordering::SeqCst);
            {
                let (lock, cvar) = &*gate;
                *lock.lock().expect("lock gate") = true;
                cvar.notify_all();
            }
            watcher.join().expect("join gate watcher");

            let state = rig.daemon.client.get_state().expect("state");
            assert_eq!(
                state.config.restic_provider,
                ResticProvider::Automatic,
                "#151: source must stay Automatic after install completes"
            );
            assert_eq!(
                state.restic_status.binary_path.as_deref(),
                Some(system_path.as_str()),
                "#151: active binary must remain the system restic"
            );
            assert_eq!(
                state
                    .restic_status
                    .app_managed
                    .as_ref()
                    .and_then(|a| a.version.as_deref()),
                Some(RELEASE),
                "#151: app-managed restic must report the installed version"
            );
            rig.daemon.stop();
        },
    );
}

/// A custom restic path that does not exist: the settings show the reason in English and
/// German with the path as plain text, and the raw reason under «Details».
#[test]
fn restic_path_problem_gui_reason_and_details() {
    run_isolated_test(
        "restic_path_problem_gui_reason_and_details",
        "KESTIC_M5_GUI_RESTIC_PATH_PROBLEM_INNER",
        |root| {
            let path = root.join("<b>missing</b>").join("restic");
            let rig = start_with_source(root, Some(ResticProvider::Custom { path: path.clone() }));
            let path = path.to_string_lossy();
            for lang in ["en", "de"] {
                super::run_m5_gui_smoke(
                    root,
                    "m5-restic-path-problem",
                    "wide",
                    lang,
                    &super::m5_artifact("restic-path-problem", "wide", lang),
                    &[("KESTIC_SMOKE_CUSTOM_PATH", &path)],
                );
            }
            rig.daemon.stop();
        },
    );
}

/// One editor fixture: a single default backup (daily 12:00, AC power + network) on a vault
/// with the known networks `HomeWifi` and `OfficeWifi`.
fn editor_env(root: &Path) -> (DaemonRig, StdFakes, Destination, BackupId) {
    let fakes = gui_fakes(false, &["HomeWifi", "OfficeWifi"]);
    let rig = DaemonRig::start_on(
        root,
        &latest_variant(),
        "",
        KESTIC_BUS_NAME,
        datetime!(2026-12-01 10:00:00 UTC),
        |o| o.enable_scheduler = false,
    );
    let dest = rig.add_destination("Editor Vault", |_| {});
    let id = rig.add_backup_to(&dest, "Documents", |_| {}).id;
    (rig, fakes, dest, id)
}

fn saved_maintenance_of(rig: &DaemonRig, dest: &Destination) -> MaintenanceSchedule {
    load_config(&rig.daemon.config_path)
        .expect("load config")
        .destinations
        .into_iter()
        .find(|d| d.id == dest.id)
        .expect("saved dest")
        .maintenance
}

/// Consolidated maintenance editor suite on one shared `editor_env`:
/// - AC-M3-14-6 (a)–(c): every control is keyboard-reachable and has an accessible name; a
///   discarded check-frequency and clean-up change is not persisted.
/// - AC-M3-14-5, AC-M3-05-7 (a), AC-M6-34-2 (c), AC-M6-34-4 (b): shows prune preview before
///   confirming; confirmed prune schedule `Daily` is persisted (EN/DE).
#[test]
fn m3_14_5_14_6_05_7_maintenance_editor_suite() {
    run_isolated_test(
        "m3_14_5_14_6_05_7_maintenance_editor_suite",
        "KESTIC_M3_GUI_MAINT_INNER",
        |root| {
            let (rig, _fakes, dest, _id) = editor_env(root);
            // AC-M3-14-6: keyboard navigation, accessible names, and discard leaves config intact.
            let before = saved_maintenance_of(&rig, &dest);
            super::run_smoke_ephemeral_with_env(
                root,
                "m3-maintenance-editor-discard",
                "wide",
                "en",
                &[],
            );
            let after = saved_maintenance_of(&rig, &dest);
            assert_eq!(
                after.check, before.check,
                "AC-M3-14-6 (c): discarded check frequency change must NOT be persisted"
            );
            assert_eq!(
                after.prune, before.prune,
                "AC-M3-14-6 (c): discarded clean-up change must NOT be persisted"
            );
            // AC-M3-14-5, AC-M3-05-7 (a): prune preview confirmation persists Daily.
            super::run_smoke_with_env(
                root,
                "m3-maintenance-editor-prune-confirm",
                "wide",
                "en",
                "target/smoke-artifacts/m3-prune-confirm-wide-en.png",
                &[],
            );
            let saved = saved_maintenance_of(&rig, &dest);
            assert!(
                matches!(saved.prune, MaintenanceEntrySchedule::Daily { .. }),
                "AC-M3-14-5: expected confirmed prune schedule Daily persisted: {:?}",
                saved.prune
            );
            // German pass on the default schedule.
            rig.daemon
                .client
                .update_destination_maintenance(&dest.id.to_string(), &Default::default())
                .expect("reset maintenance");
            super::run_smoke_ephemeral_with_env(
                root,
                "m3-maintenance-editor-prune-confirm",
                "wide",
                "de",
                &[],
            );
            rig.daemon.stop();
        },
    );
}

/// The destination detail page shows «Maintenance running» while a scheduled maintenance run is
/// active (its `prune` is held) and resets it after the run has ended, without any action in the
/// GUI.
#[test]
fn finding4_destination_page_resets_maintenance_running_after_the_run() {
    run_isolated_test(
        "finding4_destination_page_resets_maintenance_running_after_the_run",
        "KESTIC_FINDING4_INNER",
        |root| {
            // Friday 2026-12-04 11:59:30 and Sunday 2026-12-06 12:00:05 Europe/Zurich: prune
            // (every Sunday) and check (first Sunday) are due on Sunday.
            let friday = datetime!(2026-12-04 10:59:30 UTC);
            let sunday_1200 = datetime!(2026-12-06 11:00:05 UTC);
            let _fakes = StdFakes::start_with(FakeSetup {
                active_network: Some("HomeWifi"),
                known_networks: &["HomeWifi"],
                ..FakeSetup::default()
            });
            let rig =
                DaemonRig::start_on(root, &latest_variant(), "", KESTIC_BUS_NAME, friday, |o| {
                    o.enable_scheduler = true;
                });
            let dest = rig.add_destination("Status Vault", |_| {});
            // One whole scheduler tick records the maintenance baseline.
            rig.clock.wait_ticks(2);
            rig.wrapper.hold("prune");
            rig.clock.set(sunday_1200);
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(30),
                "maintenance running",
                |s| {
                    s.destinations
                        .iter()
                        .any(|d| d.destination.id == dest.id && d.maintenance_running)
                },
            );
            let marker = root.join("maintenance-running-seen");
            let scene_ended = AtomicBool::new(false);
            std::thread::scope(|scope| {
                scope.spawn(|| {
                    while !marker.exists() && !scene_ended.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    rig.wrapper.release("prune");
                });
                // Ends the helper thread also when the scene fails before writing the marker.
                let _end_helper = SetOnDrop(&scene_ended);
                super::run_smoke_ephemeral_with_env(
                    root,
                    "m3-maintenance-status-reset",
                    "wide",
                    "en",
                    &[("KESTIC_SMOKE_MARKER", marker.to_str().expect("utf-8 path"))],
                );
            });
            rig.daemon.stop();
        },
    );
}

#[test]
fn m8_s547_destination_untagged_and_foreign_cleanup() {
    run_isolated_test(
        "m8_s547_destination_untagged_and_foreign_cleanup",
        "KESTIC_M8_547_GUI_INNER",
        |root| {
            let variant = latest_variant();
            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                let sub_root = root.join(format!("{layout}-{lang}"));
                fs::create_dir_all(&sub_root).unwrap();
                let smoke_rig =
                    GuiSmokeRig::start_with(&sub_root, datetime!(2026-12-14 10:00:00 UTC), |o| {
                        o.enable_scheduler = false;
                    });
                let rig = smoke_rig.rig;
                let fx = rig.add_backup("Home", |_| {});

                // Seed 2 foreign backup snapshots `kestic:foraaaaa` (exercises plural i18np).
                let foreign_src = sub_root.join("foreign-src");
                fs::create_dir_all(&foreign_src).unwrap();
                for (fname, content) in [("f1.txt", b"foreign1"), ("f2.txt", b"foreign2")] {
                    fs::write(foreign_src.join(fname), content).unwrap();
                    let out = Command::new(&variant.bin)
                        .env("RESTIC_REPOSITORY", &fx.repo_dir)
                        .env("RESTIC_PASSWORD", &fx.password)
                        .args([
                            "backup",
                            foreign_src.to_str().unwrap(),
                            "--host",
                            "other-laptop",
                            "--tag",
                            "kestic:foraaaaa",
                        ])
                        .output()
                        .unwrap();
                    assert!(out.status.success());
                }

                // Seed a foreign snapshot with HTML markup in --host (V-06 PlainText regression).
                let out_evil = Command::new(&variant.bin)
                    .env("RESTIC_REPOSITORY", &fx.repo_dir)
                    .env("RESTIC_PASSWORD", &fx.password)
                    .args([
                        "backup",
                        foreign_src.to_str().unwrap(),
                        "--host",
                        "<b>evil&amp;host</b>",
                        "--tag",
                        "kestic:forbbbbb",
                    ])
                    .output()
                    .unwrap();
                assert!(out_evil.status.success());

                let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated bus");
                let scene = "m8-s547-cleanup";
                SmokeContext {
                    kestic_bin: &find_kestic_binary(),
                    iso: &IsolatedEnv::adopt(&sub_root),
                    dbus_addr: &dbus_addr,
                }
                .run_with_env(
                    scene,
                    layout,
                    lang,
                    &format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png"),
                    &[],
                    &[],
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M15-747-1 (a), (b): Permanent 'Run Maintenance Now…' button on DestinationDetailPage
/// and shared confirmation dialog from permanent button, pendingForget banner, and
/// BackupFullConfigPage across EN/DE and wide/narrow layouts, plus verifying the confirmed
/// maintenance run executes `forget`, `prune`, and `check` and clears `pending_forget`.
#[test]
fn ac_m15_747_1_run_maintenance_button_and_dialog() {
    run_isolated_test(
        "ac_m15_747_1_run_maintenance_button_and_dialog",
        "KESTIC_M15_747_GUI_INNER",
        |root| {
            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                let sub_root = root.join(format!("{layout}-{lang}"));
                fs::create_dir_all(&sub_root).unwrap();
                let backup_id;
                let dest_id;
                {
                    let smoke_rig = GuiSmokeRig::start_with(
                        &sub_root,
                        datetime!(2026-12-22 10:00:00 UTC),
                        |o| o.enable_scheduler = false,
                    );
                    let fx = smoke_rig.rig.add_backup("Home", |_| {});
                    backup_id = fx.backup.id.clone();
                    dest_id = fx.dest.id;
                    smoke_rig.rig.daemon.stop();
                }

                let state_dir = sub_root.join("state").join("kestic");
                let hist = RunHistory::open(&state_dir).expect("open RunHistory");
                hist.set_pending_forget(&backup_id, true)
                    .expect("set pending_forget");
                drop(hist);

                let smoke_rig2 =
                    GuiSmokeRig::start_with(&sub_root, datetime!(2026-12-22 10:00:00 UTC), |o| {
                        o.enable_scheduler = false;
                    });
                let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated bus");
                let scene = "m15-747-run-maintenance";
                SmokeContext {
                    kestic_bin: &find_kestic_binary(),
                    iso: &IsolatedEnv::adopt(&sub_root),
                    dbus_addr: &dbus_addr,
                }
                .run_with_env(
                    scene,
                    layout,
                    lang,
                    &format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png"),
                    &[],
                    &[],
                );

                // Wait for the confirmed maintenance run to finish and verify it executed
                // catch-up forget, prune, and check and cleared pending_forget.
                let mut verified = false;
                wait_until_within(
                    Duration::from_secs(30),
                    "confirmed maintenance run finishes with prune and check",
                    || {
                        let st = smoke_rig2.rig.daemon.client.get_state().expect("get_state");
                        let dest = st
                            .destinations
                            .iter()
                            .find(|d| d.destination.id == dest_id)
                            .expect("destination");
                        let backup = st
                            .backups
                            .iter()
                            .find(|b| b.backup.id == backup_id)
                            .expect("backup");
                        let maint_run = st.recent_runs.iter().find(|r| {
                            r.destination_id() == &dest_id && r.kind() == RunKind::Maintenance
                        });
                        if let Some(r) = maint_run
                            && r.status() == RunStatus::Ok
                            && !backup.pending_forget
                            && dest.last_prune_at_unix.is_some()
                            && dest.last_check_at_unix.is_some()
                        {
                            let detail = smoke_rig2
                                .rig
                                .daemon
                                .client
                                .get_run_detail(r.id().as_str())
                                .expect("get_run_detail");
                            let stats =
                                detail.run.maintenance().expect("maintenance_stats present");
                            assert!(stats.pruned, "AC-M15-747-1 (b) prune must run");
                            assert!(stats.checked, "AC-M15-747-1 (b) check must run");
                            assert!(
                                detail
                                    .run
                                    .commands()
                                    .iter()
                                    .any(|c| c.args.iter().any(|a| a == "prune")),
                                "AC-M15-747-1 (b) prune command recorded"
                            );
                            assert!(
                                detail
                                    .run
                                    .commands()
                                    .iter()
                                    .any(|c| c.args.iter().any(|a| a == "check")),
                                "AC-M15-747-1 (b) check command recorded"
                            );
                            verified = true;
                            true
                        } else {
                            false
                        }
                    },
                );
                assert!(
                    verified,
                    "AC-M15-747-1 (b) confirmed maintenance run did not complete with prune + check"
                );
                smoke_rig2.rig.daemon.stop();
            }
        },
    );
}

fn usb_fs(device: &str, uuid: &str, label: &str, mount_point: &Path) -> FakeUDisks2Filesystem {
    FakeUDisks2Filesystem {
        device_name: device.to_string(),
        label: label.to_string(),
        uuid: uuid.to_string(),
        mount_points: vec![mount_point.to_string_lossy().into_owned()],
        drive_name: format!("drive_{device}"),
        size_bytes: 64 * 1024 * 1024 * 1024,
        removable: true,
        connection_bus: "usb".to_string(),
    }
}

/// Issue #708 offscreen GUI smoke test (`AC-M9-708-1`, `AC-M9-708-3`): USB plug-in schedule option/reminder and eject/unplugged status.
#[test]
fn issue_708_usb_plugin_schedule_status_and_eject_gui_smoke() {
    run_isolated_test(
        "issue_708_usb_plugin_schedule_status_and_eject_gui_smoke",
        "KESTIC_M9_708_GUI_INNER",
        |root| {
            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                let sub_root = root.join(format!("{layout}-{lang}"));
                fs::create_dir_all(&sub_root).unwrap();

                let udisks = FakeUDisks2Handle::start();
                let mount_dir = sub_root.join("media").join("USB-Disk");
                let usb_repo = mount_dir.join("kestic-repo");
                let usb_src = sub_root.join("photos");
                fs::create_dir_all(&usb_repo).unwrap();
                fs::create_dir_all(&usb_src).unwrap();
                fs::write(usb_src.join("photo.jpg"), b"data").unwrap();

                udisks.add_filesystem(usb_fs("sdb1", "uuid-usb-708", "USB-Disk", &mount_dir));

                let smoke_rig =
                    GuiSmokeRig::start_with(&sub_root, datetime!(2026-12-22 10:00:00 UTC), |o| {
                        o.enable_scheduler = false;
                    });

                // Standard non-removable backup ("Home").
                let _nas_fx = smoke_rig.rig.add_backup("Home", |_| {});

                // Removable USB destination ("USB-Disk") + backup ("Photos") with one completed Ok run.
                let usb_dest =
                    Destination::new("USB-Disk", DestinationKind::Local { path: usb_repo })
                        .expect("usb dest");
                let usb_dest_id = usb_dest.id.clone();
                smoke_rig
                    .rig
                    .daemon
                    .client
                    .add_destination(
                        &usb_dest,
                        "init",
                        &strong_password(),
                        &BackendSecrets::default(),
                    )
                    .expect("add usb destination");

                let mut usb_backup = Backup::new("Photos", Source::folder(&usb_src), usb_dest_id)
                    .expect("usb backup");
                usb_backup.schedule = Schedule::ManualOnly;
                let usb_backup_id = usb_backup.id.clone();
                smoke_rig
                    .rig
                    .daemon
                    .client
                    .add_backup(&usb_backup)
                    .expect("add usb backup");

                smoke_rig
                    .rig
                    .daemon
                    .client
                    .start_backup(usb_backup_id.as_str())
                    .expect("start initial usb backup");
                wait_until_within(
                    Duration::from_secs(30),
                    "initial usb backup finishes Ok",
                    || {
                        let st = smoke_rig.rig.daemon.client.get_state().expect("get_state");
                        st.backups
                            .iter()
                            .find(|b| b.backup.id == usb_backup_id)
                            .and_then(|b| b.last_run.as_ref())
                            .is_some_and(|r| r.status() == RunStatus::Ok)
                    },
                );

                let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated bus");
                let scene = "m9-s708-usb-plugin";
                SmokeContext {
                    kestic_bin: &find_kestic_binary(),
                    iso: &IsolatedEnv::adopt(&sub_root),
                    dbus_addr: &dbus_addr,
                }
                .run_with_env(
                    scene,
                    layout,
                    lang,
                    &format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png"),
                    &[],
                    &[],
                );

                let st = smoke_rig.rig.daemon.client.get_state().expect("get_state");
                let saved_usb = st
                    .backups
                    .iter()
                    .find(|b| b.backup.id == usb_backup_id)
                    .expect("usb backup present");
                assert_eq!(
                    saved_usb.backup.schedule,
                    Schedule::OnConnect {
                        min_interval_hours: 12
                    },
                    "OnConnect schedule with 12h cooldown saved ({layout}-{lang})"
                );
                assert_eq!(
                    saved_usb.backup.unplugged_reminder_days,
                    Some(10),
                    "unplugged_reminder_days = Some(10) saved ({layout}-{lang})"
                );
                assert_eq!(
                    udisks.recorded_calls(),
                    vec![
                        "Unmount:sdb1".to_string(),
                        "PowerOff:drive_sdb1".to_string()
                    ],
                    "Safely Remove triggered UDisks2 Unmount + PowerOff ({layout}-{lang})"
                );
                smoke_rig.rig.daemon.stop();
                drop(udisks);
            }
        },
    );
}
