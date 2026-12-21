// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Offscreen GUI smoke tests for Milestone M5 against an in-process daemon on an isolated
//! session bus. The daemon searches `ssh` and `rclone` in a temp directory of its own (`PATH`
//! fake), so the tests never depend on the programs installed on the machine.

use crate::common;

use common::fakes::{FakeUDisks2Filesystem, FakeUDisks2Handle};
use common::m3::{FakeSetup, M3DaemonOpts, M3Rig, StdFakes, latest_variant};
use common::release::{serve, trust};
use common::{SYSTEM_PROGRAMS_DIR, run_isolated_test, run_isolated_test_with_system_programs};
use kestic_core::config::{AppConfig, save_config};
use kestic_core::destination::sftp::KnownHostsPaths;
use kestic_core::model::{DestinationKind, ResticProvider};
use kestic_core::mount::{FakeMountInspector, FakeMountState, MountInspector};
use kestic_core::restic::install::{app_managed_binary, kestic_data_dir};
use kestic_daemon::dbus_api::{DestinationTypeDto, KESTIC_BUS_NAME};
use kestic_i18n::codes::DestinationTypeCode;
use kestic_test_support::gui::{
    DARK_ICON_THEME_ENV, IsolatedEnv, assert_smoke_png, set_dark_theme,
};
use kestic_test_support::release_mock::{ReleaseFiles, Route, TestSigningKey, asset_path};
use kestic_test_support::s3_server::S3ServerGuard;
use kestic_test_support::sftp_server::SftpServerGuard;
use kestic_test_support::tools::{free_loopback_port, write_executable};
use kestic_test_support::workspace::workspace_root;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use time::macros::datetime;

fn smoke_artifact(name: &str, layout: &str, lang: &str) -> String {
    format!("target/smoke-artifacts/m5-{name}-{layout}-{lang}.png")
}

fn run_m5_gui_smoke(
    root: &Path,
    scenario: &str,
    layout: &str,
    lang: &str,
    screenshot_rel: &str,
    extra_env: &[(&str, &str)],
) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_with_env(scenario, layout, lang, screenshot_rel, &[], extra_env);
}

fn run_m5_gui_smoke_ephemeral(
    root: &Path,
    scenario: &str,
    layout: &str,
    lang: &str,
    extra_env: &[(&str, &str)],
) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_ephemeral_with_env(scenario, layout, lang, &[], extra_env);
}

/// A program directory holding only a stand-in for `ssh`, and a daemon that searches it.
fn start_with_ssh_only(root: &Path) -> (M3Rig, StdFakes, PathBuf) {
    start_with_ssh_only_and(root, |_| {})
}

/// [`start_with_ssh_only`] with further daemon options set by `configure`.
fn start_with_ssh_only_and(
    root: &Path,
    configure: impl FnOnce(&mut M3DaemonOpts<'_>),
) -> (M3Rig, StdFakes, PathBuf) {
    let programs = root.join("programs");
    fs::create_dir_all(&programs).expect("mkdir programs");
    write_executable(&programs.join("ssh"), "#!/bin/sh\nexit 0\n");
    let fakes = StdFakes::start_with(FakeSetup::default());
    let search_path = programs.clone().into_os_string();
    let rig = M3Rig::start_on(
        root,
        &latest_variant(),
        "",
        KESTIC_BUS_NAME,
        datetime!(2026-12-01 10:00:00 UTC),
        |o| {
            o.program_search_path = Some(search_path);
            configure(o);
        },
    );
    (rig, fakes, programs)
}

fn ready(types: &[DestinationTypeDto], kind: DestinationTypeCode) -> bool {
    types
        .iter()
        .find(|t| t.kind == kind)
        .unwrap_or_else(|| panic!("{} missing in {types:?}", kind.as_str()))
        .ready
}

/// Consolidated M5-S02/S03/S04 destination wizard types and forms suite on one shared
/// `start_with_ssh_only` daemon:
/// - AC-M5-04-1 & AC-M5-04-3: `ListDestinationTypes` reports SFTP ready and rclone needing
///   installation; wizard shows ready cards first and rclone install help (`rclone`, no Discover,
///   `sudo apt install rclone`). Keeps `m5-destination-types-wide-en.png` (`packaging/screenshots.tsv`).
/// - AC-M5-04-4: «Check Again» finds `rclone` added later. Keeps `m5-destination-types-check-again`
///   light + dark wide/en (`site/src/screenshots.ts`).
/// - AC-M5-02-3: S3 form against `rclone serve s3` (wrong key action, missing bucket, nothing saved).
/// - AC-M5-03-1/4/7/8: generic Cloud Storage form (B2, reserved vars, missing credentials).
/// - M5-S03 rclone card: opens generic form asking for rclone remote only.
#[test]
fn ac_m5_02_03_04_destination_wizard_types_and_forms() {
    run_isolated_test(
        "ac_m5_02_03_04_destination_wizard_types_and_forms",
        "KESTIC_M5_GUI_TYPES_INNER",
        |root| {
            let (rig, _fakes, programs) = start_with_ssh_only(root);
            let client = &rig.daemon.client;
            let types = client
                .list_destination_types()
                .expect("ListDestinationTypes");
            // (a)
            assert!(
                ready(&types, DestinationTypeCode::Sftp),
                "(a) SFTP ready over D-Bus"
            );
            // (b)
            assert!(
                !ready(&types, DestinationTypeCode::Rclone),
                "(b) rclone needs installation over D-Bus"
            );
            run_m5_gui_smoke(
                root,
                "m5-destination-types",
                "wide",
                "en",
                &smoke_artifact("destination-types", "wide", "en"),
                &[],
            );
            run_m5_gui_smoke(
                root,
                "m5-destination-types",
                "wide",
                "de",
                &smoke_artifact("destination-types", "wide", "de"),
                &[],
            );
            run_m5_gui_smoke_ephemeral(root, "m5-destination-types", "narrow", "en", &[]);

            // AC-M5-04-4: Check Again finds rclone added later
            write_executable(&programs.join("rclone"), "#!/bin/sh\nexit 0\n");
            assert!(
                ready(
                    &client.list_destination_types().expect("list again"),
                    DestinationTypeCode::Rclone
                ),
                "(a) rclone ready on the next call"
            );
            fs::remove_file(programs.join("rclone")).expect("remove rclone again");
            let program_dir = programs.to_str().expect("utf-8 path");
            // AC-M9-217-2 (b): renders wide EN + DE light & dark destination-types screenshots (`1180x740`).
            for (lang, dark) in [("en", false), ("de", false), ("en", true), ("de", true)] {
                let cfg_dir = IsolatedEnv::adopt(root).cfg;
                set_dark_theme(&cfg_dir, dark);
                let shot = if dark {
                    "destination-types-check-again-dark"
                } else {
                    "destination-types-check-again"
                };
                let artifact = smoke_artifact(shot, "wide", lang);
                let mut env = vec![("KESTIC_SMOKE_PROGRAM_DIR", program_dir)];
                if dark {
                    env.push(DARK_ICON_THEME_ENV);
                }
                run_m5_gui_smoke(
                    root,
                    "m5-destination-types-check-again",
                    "wide",
                    lang,
                    &artifact,
                    &env,
                );
                set_dark_theme(&cfg_dir, false);
                assert_smoke_png(&artifact, (1180, 740));
                fs::remove_file(programs.join("rclone")).expect("the scenario wrote rclone");
            }

            // M5-S02: S3 form against rclone serve s3
            let server = S3ServerGuard::start(&root.join("s3-data"), "other");
            let s3_env = [
                ("KESTIC_SMOKE_S3_ENDPOINT", server.endpoint.as_str()),
                ("KESTIC_SMOKE_S3_ACCESS_KEY", server.access_key.as_str()),
                ("KESTIC_SMOKE_S3_SECRET_KEY", server.secret_key.as_str()),
            ];
            run_m5_gui_smoke(
                root,
                "m5-s3-form",
                "wide",
                "en",
                &smoke_artifact("s3-form-wrong-key", "wide", "en"),
                &s3_env,
            );
            for (layout, lang) in [("wide", "de"), ("narrow", "en")] {
                run_m5_gui_smoke_ephemeral(root, "m5-s3-form", layout, lang, &s3_env);
            }

            // M5-S03: Generic Cloud Storage form
            run_m5_gui_smoke(
                root,
                "m5-generic-form",
                "wide",
                "en",
                &smoke_artifact("generic-form", "wide", "en"),
                &[],
            );
            for (layout, lang) in [("wide", "de"), ("narrow", "en")] {
                run_m5_gui_smoke_ephemeral(root, "m5-generic-form", layout, lang, &[]);
            }

            // M5-S03: rclone form with rclone present
            write_executable(&programs.join("rclone"), "#!/bin/sh\nexit 0\n");
            run_m5_gui_smoke(
                root,
                "m5-rclone-form",
                "wide",
                "en",
                &smoke_artifact("rclone-form", "wide", "en"),
                &[],
            );
            for (layout, lang) in [("wide", "de"), ("narrow", "en")] {
                run_m5_gui_smoke_ephemeral(root, "m5-rclone-form", layout, lang, &[]);
            }

            let state = client.get_state().expect("GetState");
            assert!(
                state.destinations.is_empty(),
                "wizard form checks must save no destinations: {:?}",
                state.destinations
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M5-05-1 (GUI part of the D-Bus test in `m5_s05_drives`): the UDisks2 fake reports the
/// removable drive «USB-Disk» next to an internal disk; the type «External Drive / USB» offers
/// (a) the drive with name and mount point, and choosing it sets the path. Screenshots in
/// English and German, wide and narrow.
#[test]
fn m5_05_1_gui_drive_type_offers_the_removable_drive() {
    run_isolated_test(
        "m5_05_1_gui_drive_type_offers_the_removable_drive",
        "KESTIC_M5_GUI_DRIVES_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            for (device, label, mount_point, removable) in [
                ("sdb1", "USB-Disk", "/media/user/USB-Disk", true),
                ("nvme0n1p2", "System", "/", false),
            ] {
                udisks.add_filesystem(FakeUDisks2Filesystem {
                    device_name: device.to_string(),
                    label: label.to_string(),
                    uuid: format!("uuid-{device}"),
                    mount_points: vec![mount_point.to_string()],
                    drive_name: format!("drive_{device}"),
                    size_bytes: 64_000_000_000,
                    removable,
                    connection_bus: if removable { "usb" } else { "" }.to_string(),
                });
            }
            let (rig, _fakes, _programs) = start_with_ssh_only(root);
            run_m5_gui_smoke(
                root,
                "m5-drive-list",
                "wide",
                "en",
                &smoke_artifact("drive-list", "wide", "en"),
                &[],
            );
            for (layout, lang) in [("wide", "de"), ("narrow", "en")] {
                run_m5_gui_smoke_ephemeral(root, "m5-drive-list", layout, lang, &[]);
            }
            rig.daemon.stop();
        },
    );
}

/// AC-M4-01-7 for the removable drives of «External Drive / USB»: with two drives from the
/// UDisks2 fake the list is one Tab stop; (a) Tab enters it on the first drive, (b) Down and
/// Space choose the second, (c) Tab leaves it and Shift+Tab comes back, (d) no drive is a Tab
/// stop of its own. Screenshot in English, wide.
#[test]
fn ac_m4_01_7_drive_list_is_one_tab_stop() {
    run_isolated_test(
        "ac_m4_01_7_drive_list_is_one_tab_stop",
        "KESTIC_M5_GUI_DRIVE_KEYS_INNER",
        |root| {
            let udisks = FakeUDisks2Handle::start();
            for (device, label, mount_point) in [
                ("sdb1", "USB-Disk", "/media/user/USB-Disk"),
                ("sdc1", "Stick", "/media/user/Stick"),
            ] {
                udisks.add_filesystem(FakeUDisks2Filesystem {
                    device_name: device.to_string(),
                    label: label.to_string(),
                    uuid: format!("uuid-{device}"),
                    mount_points: vec![mount_point.to_string()],
                    drive_name: format!("drive_{device}"),
                    size_bytes: 64_000_000_000,
                    removable: true,
                    connection_bus: "usb".to_string(),
                });
            }
            let (rig, _fakes, _programs) = start_with_ssh_only(root);
            run_m5_gui_smoke_ephemeral(root, "m5-drive-list-keys", "wide", "en", &[]);
            rig.daemon.stop();
        },
    );
}

/// AC-M5-05-2 (GUI part; detection in `core`, D-Bus in `m5_s05_drives`): a folder on a CIFS
/// mount (mountinfo fake); the wizard (a) warns that restic advises against repositories on
/// CIFS/SMB shares and keeps «Next» disabled until the warning is confirmed, and (b) saves the
/// destination after the confirmation. Screenshots of the warning in English and German.
#[test]
fn m5_05_2_gui_cifs_warning_needs_confirmation() {
    run_isolated_test(
        "m5_05_2_gui_cifs_warning_needs_confirmation",
        "KESTIC_M5_GUI_CIFS_INNER",
        |root| {
            let share = root.join("mnt").join("nas");
            fs::create_dir_all(&share).expect("mkdir share");
            let mounts = Arc::new(FakeMountInspector::new(FakeMountState {
                mountinfo: format!(
                    "110 25 0:45 / {} rw,relatime - cifs //nas/backups rw\n",
                    share.display()
                ),
                ..FakeMountState::default()
            }));
            let (rig, _fakes, _programs) = start_with_ssh_only_and(root, |o| {
                o.mount_inspector = Some(Arc::clone(&mounts) as Arc<dyn MountInspector>);
            });
            for lang in ["en", "de"] {
                let repo = share.join(format!("kestic-{lang}"));
                fs::create_dir_all(&repo).expect("mkdir repo");
                let repo_text = repo.to_str().expect("utf-8 path");
                run_m5_gui_smoke(
                    root,
                    "m5-cifs-note",
                    "wide",
                    lang,
                    &smoke_artifact("cifs-note", "wide", lang),
                    &[("KESTIC_SMOKE_CIFS_DIR", repo_text)],
                );
                // (b)
                let state = rig.daemon.client.get_state().expect("GetState");
                assert!(
                    state.destinations.iter().any(|d| matches!(
                        &d.destination.kind,
                        DestinationKind::Local { path } if path == &repo
                    )),
                    "(b) destination on the share saved ({lang}): {:?}",
                    state.destinations
                );
            }
            rig.daemon.stop();
        },
    );
}

/// M5-S01 (GUI parts of AC-M5-01-1 and AC-M5-01-4 (a)): the SFTP form with host, port, user,
/// path and the hint on the SSH key and the ssh-agent; the connection test against an unknown
/// server asks with key type and SHA256 fingerprint, and «Trust Server» lets the test pass. The
/// C++ scenario checks each part; Kestic's `known_hosts` is removed before every run, so each
/// language meets an unknown server.
#[test]
fn m5_01_gui_sftp_form_asks_to_trust_an_unknown_server() {
    run_isolated_test(
        "m5_01_gui_sftp_form_asks_to_trust_an_unknown_server",
        "KESTIC_M5_GUI_SFTP_INNER",
        |root| {
            let _fakes = StdFakes::start_with(FakeSetup::default());
            let server = SftpServerGuard::start(&root.join("sshd"));
            let rig = M3Rig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 10:00:00 UTC),
                |opts| opts.ssh_config = Some(server.ssh_config.clone()),
            );
            let paths = KnownHostsPaths::from_env().expect("known_hosts paths");
            let fingerprint = server.host_key_fingerprint();
            let port = server.port.to_string();
            for (layout, lang, persistent) in [
                ("wide", "en", true),
                ("wide", "de", false),
                ("narrow", "en", false),
                ("narrow", "de", true),
            ] {
                let _ = fs::remove_file(&paths.kestic);
                let repo = root.join(format!("sftp-repo-{layout}-{lang}"));
                let sftp_env = [
                    ("KESTIC_SMOKE_SFTP_PORT", port.as_str()),
                    ("KESTIC_SMOKE_SFTP_USER", server.user.as_str()),
                    ("KESTIC_SMOKE_SFTP_PATH", &repo.to_string_lossy()),
                    ("KESTIC_SMOKE_SFTP_FINGERPRINT", fingerprint.as_str()),
                ];
                if persistent {
                    run_m5_gui_smoke(
                        root,
                        "m5-sftp-form",
                        layout,
                        lang,
                        &smoke_artifact("sftp-form", layout, lang),
                        &sftp_env,
                    );
                } else {
                    run_m5_gui_smoke_ephemeral(root, "m5-sftp-form", layout, lang, &sftp_env);
                }
                assert_eq!(
                    fs::read_to_string(&paths.kestic).expect("trusted key written"),
                    format!("{}\n", server.known_hosts_line()),
                    "{layout}/{lang}: the trusted key"
                );
            }
            rig.daemon.stop();
        },
    );
}

/// AC-M5-05-7 (GUI smoke): a local destination whose path is changed in «Edit Connection» to a
/// folder with a repository of its own `init` (the same password): the connection test shows (b)
/// «There is another backup destination at this address.» and (a) «Save» stays disabled; (c)
/// «Add as New Destination…» opens the wizard at its details with the entered type, path and
/// name, without the edited destination's ID or any password. The C++ scenario checks each part;
/// screenshots in English and German, wide and narrow.
#[test]
fn ac_m5_05_7_gui_other_repository_message_and_add_as_new() {
    run_isolated_test(
        "ac_m5_05_7_gui_other_repository_message_and_add_as_new",
        "KESTIC_M5_GUI_EDIT_OTHER_INNER",
        |root| {
            let _fakes = StdFakes::start_with(FakeSetup::default());
            let rig = M3Rig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 10:00:00 UTC),
                |_| {},
            );
            let (dest, password) = common::m3::add_local_destination(
                &rig.daemon.client,
                &rig.variant.bin,
                &root.join("repo"),
                "Disk",
                |_| {},
            );
            let other = root.join("other");
            let out = std::process::Command::new(&rig.variant.bin)
                .args(["-r", &other.to_string_lossy(), "--no-cache", "init"])
                .env("RESTIC_PASSWORD", &password)
                .output()
                .expect("restic init");
            assert!(out.status.success(), "restic init: {out:?}");
            for (layout, lang, persistent) in [
                ("wide", "en", true),
                ("wide", "de", false),
                ("narrow", "en", false),
                ("narrow", "de", true),
            ] {
                let edit_env = [
                    ("KESTIC_SMOKE_DEST_ID", dest.id.as_str()),
                    ("KESTIC_SMOKE_DEST_NAME", dest.name.as_str()),
                    ("KESTIC_SMOKE_OTHER_PATH", &other.to_string_lossy()),
                ];
                if persistent {
                    run_m5_gui_smoke(
                        root,
                        "m5-edit-other-repository",
                        layout,
                        lang,
                        &smoke_artifact("edit-other-repository", layout, lang),
                        &edit_env,
                    );
                } else {
                    run_m5_gui_smoke_ephemeral(
                        root,
                        "m5-edit-other-repository",
                        layout,
                        lang,
                        &edit_env,
                    );
                }
            }
            let config =
                kestic_test_support::config::load_config(&rig.daemon.config_path).expect("config");
            assert_eq!(
                config.destination(&dest.id).map(|d| &d.kind),
                Some(&dest.kind),
                "(a) the edited path was not saved"
            );
            rig.daemon.stop();
        },
    );
}

/// Newer than every real restic the tests run.
const RELEASE: &str = "0.99.0";

/// The app-managed restic of this isolated test (`$XDG_DATA_HOME/kestic/restic`).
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
fn start_with_source(root: &Path, source: Option<ResticProvider>) -> M3Rig {
    if let Some(restic_provider) = source {
        let (config_path, _) = common::m3::daemon_paths(root, "");
        fs::create_dir_all(config_path.parent().expect("cfg dir")).expect("cfg dir");
        let config = AppConfig {
            restic_provider,
            ..Default::default()
        };
        save_config(&config_path, &config).expect("save config");
    }
    M3Rig::start_on(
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
fn start_with_old_system_restic(root: &Path) -> M3Rig {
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
        run_m5_gui_smoke_ephemeral(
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
                .join(smoke_artifact(
                    "restic-download-offer-settings",
                    "wide",
                    "en",
                ))
                .to_string_lossy()
                .into_owned();
            run_m5_gui_smoke(
                root,
                "m5-restic-download-offer",
                "wide",
                "en",
                &smoke_artifact("restic-download-offer", "wide", "en"),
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
                run_m5_gui_smoke_ephemeral(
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

            run_m5_gui_smoke(
                root,
                "m5-restic-too-old",
                "wide",
                "en",
                &smoke_artifact("restic-too-old", "wide", "en"),
                &[],
            );
            run_m5_gui_smoke_ephemeral(root, "m5-restic-too-old", "wide", "de", &[]);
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
                run_m5_gui_smoke(
                    root,
                    "m5-restic-install-cancel",
                    "wide",
                    lang,
                    &smoke_artifact("restic-install-progress", "wide", lang),
                    &[],
                );
            }
            assert!(!managed_restic().exists(), "no binary after the cancel");
            drop(stalled);

            let _mock = serve(&files, &key, Vec::new());
            run_m5_gui_smoke(
                root,
                "m5-restic-install-result",
                "wide",
                "en",
                &smoke_artifact("restic-install-result", "wide", "en"),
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
                run_m5_gui_smoke(
                    root,
                    "m5-restic-versions",
                    "wide",
                    lang,
                    &smoke_artifact("restic-versions", "wide", lang),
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
                run_m5_gui_smoke(
                    root,
                    "m5-restic-switch",
                    "wide",
                    lang,
                    &smoke_artifact("restic-switch", "wide", lang),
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
            run_m5_gui_smoke_ephemeral(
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
            run_m5_gui_smoke_ephemeral(root, "m5-restic-source-download", "wide", "en", &[]);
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
            run_m5_gui_smoke_ephemeral(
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
                run_m5_gui_smoke(
                    root,
                    "m5-restic-path-problem",
                    "wide",
                    lang,
                    &smoke_artifact("restic-path-problem", "wide", lang),
                    &[("KESTIC_SMOKE_CUSTOM_PATH", &path)],
                );
            }
            rig.daemon.stop();
        },
    );
}
