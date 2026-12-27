// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Destination wizard types, cloud/SFTP/drive forms, REST/SFTP validation, form layout,
//! repository identity, shell environment copy, and host-key confirmation GUI smoke tests.

use super::m5_artifact;
use crate::common;
use common::daemon_rig::{DaemonRig, GuiSmokeRig, daemon_paths, start_gui_rig_with};
use common::fakes::{FakeSetup, FakeUDisks2Filesystem, FakeUDisks2Handle, StdFakes};
use common::isolation::latest_variant;
use common::run_isolated_test;
use common::state_wait::{dest_summary, wait_for_state};
use kestic_core::destination::sftp::KnownHostsPaths;
use kestic_core::model::DestinationKind;
use kestic_core::mount::{FakeMountInspector, FakeMountState, MountInspector};
use kestic_daemon::dbus_api::DestinationTypeDto;
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_i18n::codes::DestinationTypeCode;
use kestic_test_support::gui::{
    DARK_ICON_THEME_ENV, IsolatedEnv, assert_smoke_png, set_dark_theme,
};
use kestic_test_support::password::s3_key;
use kestic_test_support::s3_server::S3ServerGuard;
use kestic_test_support::sftp_server::{SftpServerGuard, fingerprint_of_key_line};
use kestic_test_support::tools::write_executable;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use time::macros::datetime;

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
///   light + dark wide/en (showcase screenshot manifest).
/// - AC-M5-02-3: S3 form against `rclone serve s3` (wrong key action, missing bucket, nothing saved).
/// - AC-M5-03-1/4/7/8: generic Cloud Storage form (B2, reserved vars, missing credentials).
/// - M5-S03 rclone card: opens generic form asking for rclone remote only.
#[test]
fn ac_m5_02_03_04_destination_wizard_types_and_forms() {
    run_isolated_test(
        "ac_m5_02_03_04_destination_wizard_types_and_forms",
        "KESTIC_M5_GUI_TYPES_INNER",
        |root| {
            let (rig, _fakes, programs) = super::start_with_ssh_only(root);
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
            super::run_m5_gui_smoke(
                root,
                "m5-destination-types",
                "wide",
                "en",
                &m5_artifact("destination-types", "wide", "en"),
                &[],
            );
            super::run_m5_gui_smoke(
                root,
                "m5-destination-types",
                "wide",
                "de",
                &m5_artifact("destination-types", "wide", "de"),
                &[],
            );
            super::run_m5_gui_smoke_ephemeral(root, "m5-destination-types", "narrow", "en", &[]);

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
                let artifact = m5_artifact(shot, "wide", lang);
                let mut env = vec![("KESTIC_SMOKE_PROGRAM_DIR", program_dir)];
                if dark {
                    env.push(DARK_ICON_THEME_ENV);
                }
                super::run_m5_gui_smoke(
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
            super::run_m5_gui_smoke(
                root,
                "m5-s3-form",
                "wide",
                "en",
                &m5_artifact("s3-form-wrong-key", "wide", "en"),
                &s3_env,
            );
            for (layout, lang) in [("wide", "de"), ("narrow", "en")] {
                super::run_m5_gui_smoke_ephemeral(root, "m5-s3-form", layout, lang, &s3_env);
            }

            // M5-S03: Generic Cloud Storage form
            super::run_m5_gui_smoke(
                root,
                "m5-generic-form",
                "wide",
                "en",
                &m5_artifact("generic-form", "wide", "en"),
                &[],
            );
            for (layout, lang) in [("wide", "de"), ("narrow", "en")] {
                super::run_m5_gui_smoke_ephemeral(root, "m5-generic-form", layout, lang, &[]);
            }

            // M5-S03: rclone form with rclone present
            write_executable(&programs.join("rclone"), "#!/bin/sh\nexit 0\n");
            super::run_m5_gui_smoke(
                root,
                "m5-rclone-form",
                "wide",
                "en",
                &m5_artifact("rclone-form", "wide", "en"),
                &[],
            );
            for (layout, lang) in [("wide", "de"), ("narrow", "en")] {
                super::run_m5_gui_smoke_ephemeral(root, "m5-rclone-form", layout, lang, &[]);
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
            let (rig, _fakes, _programs) = super::start_with_ssh_only(root);
            super::run_m5_gui_smoke(
                root,
                "m5-drive-list",
                "wide",
                "en",
                &m5_artifact("drive-list", "wide", "en"),
                &[],
            );
            for (layout, lang) in [("wide", "de"), ("narrow", "en")] {
                super::run_m5_gui_smoke_ephemeral(root, "m5-drive-list", layout, lang, &[]);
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
            let (rig, _fakes, _programs) = super::start_with_ssh_only(root);
            super::run_m5_gui_smoke_ephemeral(root, "m5-drive-list-keys", "wide", "en", &[]);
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
            let (rig, _fakes, _programs) = super::start_with_ssh_only_and(root, |o| {
                o.mount_inspector = Some(Arc::clone(&mounts) as Arc<dyn MountInspector>);
            });
            for lang in ["en", "de"] {
                let repo = share.join(format!("kestic-{lang}"));
                fs::create_dir_all(&repo).expect("mkdir repo");
                let repo_text = repo.to_str().expect("utf-8 path");
                super::run_m5_gui_smoke(
                    root,
                    "m5-cifs-note",
                    "wide",
                    lang,
                    &m5_artifact("cifs-note", "wide", lang),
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
            let rig = DaemonRig::start_on(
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
                    super::run_m5_gui_smoke(
                        root,
                        "m5-sftp-form",
                        layout,
                        lang,
                        &m5_artifact("sftp-form", layout, lang),
                        &sftp_env,
                    );
                } else {
                    super::run_m5_gui_smoke_ephemeral(
                        root,
                        "m5-sftp-form",
                        layout,
                        lang,
                        &sftp_env,
                    );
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
            let rig = DaemonRig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 10:00:00 UTC),
                |_| {},
            );
            let (dest, password) = common::fixtures::add_local_destination(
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
                    super::run_m5_gui_smoke(
                        root,
                        "m5-edit-other-repository",
                        layout,
                        lang,
                        &m5_artifact("edit-other-repository", layout, lang),
                        &edit_env,
                    );
                } else {
                    super::run_m5_gui_smoke_ephemeral(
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

/// Config-seeded read-only suite sharing one `GuiSmokeRig` (no `RestServerGuard` or `restic init`):
/// - AC-M6-18-2: REST form refuses an address containing a login (disables Test/Next/Save).
/// - Issue #366: REST form shows the unencrypted-connection hint for `http://` without blocking.
/// - AC-M6-19-2: SFTP form refuses a path containing a `..` segment (disables Test/Next/Save).
#[test]
fn ac_m6_18_2_366_19_2_rest_and_sftp_validation_forms() {
    run_isolated_test(
        "ac_m6_18_2_366_19_2_rest_and_sftp_validation_forms",
        "KESTIC_DEST_FORMS_VALIDATION_INNER",
        |root| {
            let sftp_fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../core/tests/fixtures/m6/config_sftp_parent.toml");
            let sftp_cfg = fs::read_to_string(sftp_fixture)
                .expect("read fixture")
                .replace("backup.invalid", "127.0.0.1")
                .replace("port = 22", "port = 9")
                .replace("/srv/x/../repo", "/srv/repo");
            let seeded_cfg = format!(
                "{sftp_cfg}\n\
                [[destinations]]\n\
                id = \"rstlogin\"\n\
                name = \"NAS\"\n\
                \n\
                [destinations.kind]\n\
                kind = \"rest\"\n\
                url = \"http://127.0.0.1:9/\"\n\
                \n\
                [destinations.secrets]\n\
                repo_password_ref = \"kestic:dest:rstlogin:repo\"\n\
                \n\
                [destinations.maintenance]\n"
            );
            let (config_path, _) = daemon_paths(root, "");
            fs::create_dir_all(config_path.parent().expect("config dir")).expect("mkdir config");
            fs::write(&config_path, seeded_cfg).expect("write seeded config");

            let smoke_rig =
                GuiSmokeRig::start_with(root, datetime!(2026-12-01 10:00:00 UTC), |opts| {
                    opts.enable_scheduler = false;
                    opts.enable_monitors = false;
                });
            let config_before = fs::read(&smoke_rig.rig.daemon.config_path).expect("config");

            let http_url = "http://127.0.0.1:9/";
            let https_url = "https://127.0.0.1:9/";
            let login_url = format!("http://{}:{}@127.0.0.1:9/", s3_key(12), s3_key(24));

            for (layout, lang) in [("wide", "en"), ("narrow", "de")] {
                super::run_smoke_with_env(
                    root,
                    "m6-rest-login",
                    layout,
                    lang,
                    &format!("target/smoke-artifacts/m6-rest-login-wizard-{layout}-{lang}.png"),
                    &[
                        ("KESTIC_SMOKE_REST_URL", http_url),
                        ("KESTIC_SMOKE_REST_LOGIN_URL", &login_url),
                        ("KESTIC_SMOKE_DEST_ID", "rstlogin"),
                    ],
                );
                super::run_smoke_with_env(
                    root,
                    "m6-forms-rest-http-hint",
                    layout,
                    lang,
                    &format!(
                        "target/smoke-artifacts/m6-forms-rest-http-hint-wizard-{layout}-{lang}.png"
                    ),
                    &[
                        ("KESTIC_SMOKE_HTTP_URL", http_url),
                        ("KESTIC_SMOKE_HTTPS_URL", https_url),
                        ("KESTIC_SMOKE_DEST_ID", "rstlogin"),
                    ],
                );
                super::run_smoke_with_env(
                    root,
                    "m6-sftp-parent",
                    layout,
                    lang,
                    &format!("target/smoke-artifacts/m6-sftp-parent-wizard-{layout}-{lang}.png"),
                    &[("KESTIC_SMOKE_DEST_ID", "sftpdots")],
                );
            }
            assert_eq!(
                fs::read(&smoke_rig.rig.daemon.config_path).expect("config"),
                config_before,
                "nothing saved"
            );
            smoke_rig.stop();
        },
    );
}

/// Shared `GuiSmokeRig` suite (shell-env runs before `m6_s51` renames the repo away):
/// - AC-M6-60-2 (a), (d): «Copy Shell Environment» fills the clipboard in EN and DE.
/// - AC-M6-51-1 (a), (b): destination detail shows repository ID and format version while
///   reachable, and retains the ID without version once unreachable.
#[test]
fn ac_m6_60_2_and_51_1_shell_env_and_repository_identity() {
    run_isolated_test(
        "ac_m6_60_2_and_51_1_shell_env_and_repository_identity",
        "KESTIC_DEST_SHELL_AND_REPO_ID_INNER",
        |root| {
            let smoke_rig =
                GuiSmokeRig::start_with(root, datetime!(2026-12-02 10:00:00 UTC), |o| {
                    o.enable_scheduler = false;
                });
            let rig = &smoke_rig.rig;
            let dest = rig.add_destination("NAS", |_| {});

            for lang in ["en", "de"] {
                super::run_smoke_ephemeral_with_env(
                    root,
                    "m6-forms-shell-environment",
                    "wide",
                    lang,
                    &[],
                );
            }

            let client = &rig.daemon.client;
            let state = client.get_state().expect("GetState");
            let summary = dest_summary(&state, &dest.id);
            let id = summary.repository_id.clone().expect("(a) repository ID");
            assert_eq!(id.len(), 64, "(a) 64 digits: {id}");
            assert!(id.bytes().all(|b| b.is_ascii_hexdigit()), "(a) hex: {id}");
            assert_eq!(summary.repository_format_version, Some(2), "(b) version 2");
            for (layout, lang) in [("wide", "en"), ("narrow", "de")] {
                super::run_smoke_with_env(
                    root,
                    "m6-forms-destination-repository",
                    layout,
                    lang,
                    &format!(
                        "target/smoke-artifacts/m6-forms-destination-repository-{layout}-{lang}.png"
                    ),
                    &[
                        ("KESTIC_SMOKE_REPOSITORY_ID", id.as_str()),
                        ("KESTIC_SMOKE_REPOSITORY_VERSION", "2"),
                    ],
                );
            }

            let DestinationKind::Local { path } = &dest.kind else {
                panic!("a local destination");
            };
            let moved = path.with_extension("away");
            fs::rename(path, &moved).expect("move the repository away");
            client.check_availability(true).expect("CheckAvailability");
            let state = wait_for_state(client, Duration::from_secs(30), "unreachable", |s| {
                !dest_summary(s, &dest.id).availability.reachable
            });
            let summary = dest_summary(&state, &dest.id);
            assert_eq!(
                summary.repository_id.as_deref(),
                Some(id.as_str()),
                "(a) the ID stays while unreachable"
            );
            assert_eq!(
                summary.repository_format_version, None,
                "(b) no version while unreachable"
            );
            super::run_smoke_with_env(
                root,
                "m6-forms-destination-repository",
                "wide",
                "en",
                "target/smoke-artifacts/m6-forms-destination-repository-unreachable-wide-en.png",
                &[
                    ("KESTIC_SMOKE_REPOSITORY_ID", id.as_str()),
                    ("KESTIC_SMOKE_REPOSITORY_VERSION", ""),
                ],
            );
            smoke_rig.stop();
        },
    );
}

/// Consolidated M6-S30 destination form layout suite on one shared daemon:
/// - AC-M6-30-1 (a): on the edit page of a destination in a wide window, the label column of the
///   form starts at the left edge of the message and of «Add as New Destination…» (EN/DE).
/// - AC-M6-30-2 (a): the result of «Test Connection» stands directly below the button (wide/narrow,
///   EN/DE).
/// - AC-M6-30-5 (a): in the generic form the header «Name»/«Value» sits directly above the first
///   variable row (wide/narrow, EN/DE).
#[test]
fn ac_m6_30_1_2_5_destination_form_layout() {
    run_isolated_test(
        "ac_m6_30_1_2_5_destination_form_layout",
        "KESTIC_M6_30_1_INNER",
        |root| {
            let _fakes = StdFakes::start_with(FakeSetup::default());
            let rig = start_gui_rig_with(root, |_| {});
            let (dest, password) = common::fixtures::add_local_destination(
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
            for (layout, lang) in [("wide", "en"), ("wide", "de"), ("narrow", "en")] {
                super::run_smoke_ephemeral_with_env(
                    root,
                    "m6-form-layout-suite",
                    layout,
                    lang,
                    &[
                        ("KESTIC_SMOKE_DEST_ID", dest.id.as_str()),
                        ("KESTIC_SMOKE_OTHER_PATH", &other.to_string_lossy()),
                    ],
                );
            }
            rig.daemon.stop();
        },
    );
}

/// AC-M6-30-6: in «Trust This Server?» (a) Tab reaches the fingerprint, (b) it can be selected
/// and copied with Ctrl+A and Ctrl+C, and (c) it is in its accessible name.
#[test]
fn ac_m6_30_6_host_key_fingerprint_by_keyboard() {
    run_isolated_test(
        "ac_m6_30_6_host_key_fingerprint_by_keyboard",
        "KESTIC_M6_30_6_INNER",
        |root| {
            let _fakes = StdFakes::start_with(FakeSetup::default());
            let server = SftpServerGuard::start(&root.join("sshd"));
            let rig = start_gui_rig_with(root, |opts| {
                opts.ssh_config = Some(server.ssh_config.clone());
            });
            let paths = KnownHostsPaths::from_env().expect("known_hosts paths");
            let fingerprint = server.host_key_fingerprint();
            let port = server.port.to_string();
            for (layout, lang) in [("wide", "en"), ("wide", "de")] {
                let _ = fs::remove_file(&paths.kestic);
                let repo = root.join(format!("sftp-repo-{layout}-{lang}"));
                super::run_smoke_ephemeral_with_env(
                    root,
                    "m6-form-host-key",
                    layout,
                    lang,
                    &[
                        ("KESTIC_SMOKE_SFTP_PORT", &port),
                        ("KESTIC_SMOKE_SFTP_USER", &server.user),
                        ("KESTIC_SMOKE_SFTP_PATH", &repo.to_string_lossy()),
                        ("KESTIC_SMOKE_SFTP_FINGERPRINT", &fingerprint),
                    ],
                );
            }
            rig.daemon.stop();
        },
    );
}

/// AC-M6-62-5: after a connection test against a server whose stored key changed, (a) the
/// result stays an error and offers «Confirm Key Again…» instead of «Trust Server…»; (b) its
/// dialog shows the stored and the new fingerprint, both in their accessible names, and the
/// warning; (c) «Cancel» takes the focus and Return does not accept the key; (d) «Accept New
/// Key» lets the test pass and Kestic's known_hosts holds the new key.
#[test]
fn ac_m6_62_5_confirm_key_again_in_the_form() {
    run_isolated_test(
        "ac_m6_62_5_confirm_key_again_in_the_form",
        "KESTIC_M6_62_5_INNER",
        |root| {
            let _fakes = StdFakes::start_with(FakeSetup::default());
            let sshd = root.join("sshd");
            let server = SftpServerGuard::start(&sshd);
            let rig = start_gui_rig_with(root, |opts| {
                opts.ssh_config = Some(server.ssh_config.clone());
            });
            let paths = KnownHostsPaths::from_env().expect("known_hosts paths");
            let old_line = server.other_key_line();
            let old_print =
                fingerprint_of_key_line(old_line.split_once(' ').map_or(&old_line, |(_, k)| k));
            let new_print = server.host_key_fingerprint();
            let port = server.port.to_string();
            let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            for lang in ["en", "de"] {
                fs::create_dir_all(paths.kestic.parent().expect("parent")).expect("data dir");
                fs::write(&paths.kestic, format!("{old_line}\n")).expect("seed known_hosts");
                fs::set_permissions(&paths.kestic, fs::Permissions::from_mode(0o600))
                    .expect("chmod known_hosts");
                let repo = root.join(format!("sftp-repo-{lang}"));
                let scene = "m6-host-key-replace";
                kestic_test_support::gui::SmokeContext {
                    kestic_bin: &common::find_kestic_binary(),
                    iso: &iso,
                    dbus_addr: &dbus_addr,
                }
                .run_with_env(
                    scene,
                    "wide",
                    lang,
                    &format!("target/smoke-artifacts/{scene}-wide-{lang}.png"),
                    &[],
                    &[
                        ("KESTIC_SMOKE_SFTP_PORT", &port),
                        ("KESTIC_SMOKE_SFTP_USER", &server.user),
                        ("KESTIC_SMOKE_SFTP_PATH", &repo.to_string_lossy()),
                        ("KESTIC_SMOKE_SFTP_FINGERPRINT", &new_print),
                        ("KESTIC_SMOKE_SFTP_OLD_FINGERPRINT", &old_print),
                    ],
                );
                let stored = fs::read_to_string(&paths.kestic).expect("read known_hosts");
                assert_eq!(
                    stored,
                    format!("{}\n", server.known_hosts_line()),
                    "(d) {lang}: Kestic's known_hosts holds only the new key"
                );
            }
            rig.daemon.stop();
        },
    );
}
