// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S02b against an in-process daemon on an isolated session bus with real restic: «Add
//! Destination» ends with the recovery kit, and the destination's kit page shows its key ID and
//! creation day but no passphrase (offscreen, English and German, wide and narrow). A repository
//! whose `keys` folder is read-only shows the result of a kit that is not active.

use crate::common;

use common::fakes::{FakeUDisks2Filesystem, FakeUDisks2Handle};
use common::m3::{M3Rig, StdFakes, latest_variant};
use common::run_isolated_test;
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::config::load_config;
use kestic_test_support::delayed_daemon::DelayedDaemon;
use kestic_test_support::password::strong_password;
use kestic_test_support::repo_template::copy_template_repo;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use time::macros::datetime;

const HOLD_CAP: Duration = Duration::from_secs(30);

fn start_gated_kit_daemon(
    dbus_addr: &str,
    back: &str,
    hold_file: std::path::PathBuf,
) -> DelayedDaemon {
    DelayedDaemon::start_gated(dbus_addr, KESTIC_BUS_NAME, back, move |member, _| {
        if matches!(
            member,
            "AddDestination" | "ConnectDestination" | "ActivateRecoveryKit"
        ) {
            DelayedDaemon::hold_until_removed(&hold_file, HOLD_CAP);
        }
    })
}

fn smoke(root: &Path, scene: &str, (layout, lang): (&str, &str), env: &[(&str, &str)]) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_with_env(
        scene,
        layout,
        lang,
        &format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png"),
        &[],
        env,
    );
}

/// The passphrase in the kit file `text`, from its line in English or German.
fn kit_passphrase(text: &str) -> &str {
    text.lines()
        .find_map(|line| {
            line.strip_prefix("Recovery passphrase: ")
                .or_else(|| line.strip_prefix("Recovery-Passphrase: "))
        })
        .expect("the kit names the passphrase")
}

/// restic `args` on `repo` with `password` (from a 0600 file that is removed afterwards).
fn restic_with(
    restic: &Path,
    repo: &Path,
    password: &str,
    dir: &Path,
    args: &[&str],
) -> std::process::Output {
    let file = dir.join("kit.pw");
    fs::write(&file, password).expect("password file");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("mode");
    let output = Command::new(restic)
        .arg("-r")
        .arg(repo)
        .arg("--password-file")
        .arg(&file)
        .args(args)
        .env("RESTIC_CACHE_DIR", dir.join("cache"))
        .output()
        .expect("run restic");
    fs::remove_file(&file).expect("remove password file");
    output
}

/// Whether restic opens `repo` with `password` (`snapshots`).
fn opens(restic: &Path, repo: &Path, password: &str, dir: &Path) -> bool {
    restic_with(restic, repo, password, dir, &["snapshots", "--json"])
        .status
        .success()
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("change mode");
}

/// AC-M6-02-8 (a) to (c): after «Add Destination» with the kit step, the kit page of the
/// destination (a) shows the key ID and the creation day, (b) holds the passphrase in no
/// property, and (c) offers «Renew Kit…». The kit saved in the wizard is the activated one: its
/// passphrase opens the repository, and the page names the recorded key.
#[test]
fn ac_m6_02_8_kit_page_shows_id_and_date_only() {
    run_isolated_test(
        "ac_m6_02_8_kit_page_shows_id_and_date_only",
        "KESTIC_M6_02B_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let back = format!("{KESTIC_BUS_NAME}.Real");
            let rig = M3Rig::start_on(
                root,
                &latest_variant(),
                "",
                &back,
                datetime!(2026-12-01 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let work = root.join("kit-work");
            fs::create_dir_all(&work).expect("work folder");
            let hold_file = work.join("hold-gate");
            let hold_str = hold_file.to_string_lossy().into_owned();
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let _stand_in = start_gated_kit_daemon(&dbus_addr, &back, hold_file);
            for (index, layout_lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ]
            .into_iter()
            .enumerate()
            {
                let name = format!("Disk {index}");
                let repo = work.join(format!("repo-{index}"));
                fs::create_dir_all(&repo).expect("repository folder");
                let kit_file = work.join(format!("kit-{index}.txt"));
                let status_file = work.join(format!("status-{index}.txt"));
                let password = strong_password();
                smoke(
                    root,
                    "m6-kit-flow",
                    layout_lang,
                    &[
                        ("KESTIC_SMOKE_DEST_NAME", name.as_str()),
                        ("KESTIC_SMOKE_FOLDER", &repo.to_string_lossy()),
                        ("KESTIC_SMOKE_NEW_PASSWORD", password.as_str()),
                        ("KESTIC_SMOKE_KIT_FILE", &kit_file.to_string_lossy()),
                        ("KESTIC_SMOKE_STATUS_FILE", &status_file.to_string_lossy()),
                        ("KESTIC_SMOKE_HOLD_FILE", &hold_str),
                    ],
                );
                let mode = fs::metadata(&kit_file)
                    .expect("kit file")
                    .permissions()
                    .mode();
                assert_eq!(mode & 0o777, 0o600, "the kit file is private");
                let kit = fs::read_to_string(&kit_file).expect("read the kit file");
                assert!(
                    opens(&rig.variant.bin, &repo, kit_passphrase(&kit), &work),
                    "the saved kit opens the repository"
                );
                let config = load_config(&rig.daemon.config_path).expect("config");
                let dest = config
                    .destinations
                    .iter()
                    .find(|d| d.name == name)
                    .expect("the destination is saved");
                let key_id = dest
                    .recovery_kit_key()
                    .map(str::to_owned)
                    .expect("a kit is recorded");
                let shown = fs::read_to_string(&status_file).expect("status line");
                assert!(
                    shown.contains(&format!("{}…", &key_id[..8])),
                    "(a) the page names the recorded key: {shown}"
                );
                fs::remove_file(&kit_file).expect("remove the kit file");
            }
            rig.daemon.stop();
        },
    );
}

/// The kit cannot be added (read-only `keys`): «Add Destination» saves the destination, says
/// that the kit is not active and leaves only by «Close»; «Create Kit…» on the kit page of
/// another destination says the same. Neither destination records a kit.
#[test]
fn kit_not_active_is_reported_in_the_wizard_and_on_the_kit_page() {
    run_isolated_test(
        "kit_not_active_is_reported_in_the_wizard_and_on_the_kit_page",
        "KESTIC_M6_02B_GUI_FAIL_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let back = format!("{KESTIC_BUS_NAME}.Real");
            let rig = M3Rig::start_on(
                root,
                &latest_variant(),
                "",
                &back,
                datetime!(2026-12-01 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let work = root.join("kit-work");
            fs::create_dir_all(&work).expect("work folder");
            let hold_file = work.join("hold-gate");
            let hold_str = hold_file.to_string_lossy().into_owned();
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let _stand_in = start_gated_kit_daemon(&dbus_addr, &back, hold_file);
            let nas = rig.add_destination("NAS", |_| {});
            let kestic_core::model::DestinationKind::Local { path: nas_repo } = &nas.kind else {
                panic!("a local destination");
            };
            set_mode(&nas_repo.join("keys"), 0o555);
            for (index, layout_lang) in [("wide", "en"), ("narrow", "de")].into_iter().enumerate() {
                let name = format!("Shared {index}");
                let repo =
                    copy_template_repo(&rig.variant.bin, &work.join(format!("repo-{index}")));
                set_mode(&repo.path.join("keys"), 0o555);
                smoke(
                    root,
                    "m6-kit-failure",
                    layout_lang,
                    &[
                        ("KESTIC_SMOKE_DEST_NAME", name.as_str()),
                        ("KESTIC_SMOKE_DEST_ID", nas.id.as_str()),
                        ("KESTIC_SMOKE_FOLDER", &repo.path.to_string_lossy()),
                        ("KESTIC_SMOKE_REPO_PASSWORD", repo.password.as_str()),
                        (
                            "KESTIC_SMOKE_KIT_FILE",
                            &work
                                .join(format!("cancelled-kit-{index}.txt"))
                                .to_string_lossy(),
                        ),
                        ("KESTIC_SMOKE_HOLD_FILE", &hold_str),
                    ],
                );
                let config = load_config(&rig.daemon.config_path).expect("config");
                let saved = config
                    .destinations
                    .iter()
                    .find(|d| d.name == name)
                    .expect("the destination is saved");
                assert_eq!(saved.recovery_kit_key(), None, "no kit recorded for {name}");
                set_mode(&repo.path.join("keys"), 0o755);
            }
            let config = load_config(&rig.daemon.config_path).expect("config");
            let nas_saved = config.destination(&nas.id).expect("NAS");
            assert_eq!(
                nas_saved.recovery_kit_key(),
                None,
                "no kit recorded for NAS"
            );
            set_mode(&nas_repo.join("keys"), 0o755);
            rig.daemon.stop();
        },
    );
}

/// AC-M6-02-1 (a), (b), AC-M6-02-3 (a) and AC-M6-03-5 (a)-(c) through «Set up first backup»:
/// the kit stage follows the password, saving inside the chosen source (the home folder) writes
/// the kit file with mode 0600 and shows a Warning banner while saving outside shows a Positive
/// banner, and after saving (a) the repository has two keys, (b) the configuration records the
/// recovery key, and the passphrase of the saved kit opens the repository.
fn run_onboarding_kit_smoke(root: &Path, layout_lang: (&str, &str)) {
    let _fakes = StdFakes::start();
    let back = format!("{KESTIC_BUS_NAME}.Real");
    let rig = M3Rig::start_on(
        root,
        &latest_variant(),
        "",
        &back,
        datetime!(2026-12-01 10:00:00 UTC),
        |o| o.enable_scheduler = false,
    );
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    let _stand_in = start_gated_kit_daemon(&dbus_addr, &back, root.join("unused-hold-gate"));
    let work = root.join("kit-work");
    let repo = work.join("repo");
    // The default source of the wizard: the (isolated) home folder.
    let source = kestic_test_support::gui::IsolatedEnv::adopt(root).home;
    fs::create_dir_all(&repo).expect("repository folder");
    let kit_file = work.join("kit.txt");
    let password = strong_password();
    smoke(
        root,
        "m6-kit-onboarding",
        layout_lang,
        &[
            ("KESTIC_SMOKE_DEST_NAME", "Disk"),
            ("KESTIC_SMOKE_FOLDER", &repo.to_string_lossy()),
            ("KESTIC_SMOKE_SOURCE", &source.to_string_lossy()),
            ("KESTIC_SMOKE_NEW_PASSWORD", password.as_str()),
            ("KESTIC_SMOKE_KIT_FILE", &kit_file.to_string_lossy()),
        ],
    );
    let keys = restic_with(
        &rig.variant.bin,
        &repo,
        password.as_str(),
        &work,
        &["key", "list", "--json"],
    );
    let keys: Vec<serde_json::Value> = serde_json::from_slice(&keys.stdout).expect("key list");
    assert_eq!(keys.len(), 2, "(a) the password key and the recovery key");
    let config = load_config(&rig.daemon.config_path).expect("config");
    let dest = config
        .destinations
        .iter()
        .find(|d| d.name == "Disk")
        .expect("the destination is saved");
    let key_id = dest
        .recovery_kit_key()
        .map(str::to_owned)
        .expect("(b) a kit is recorded");
    assert!(
        keys.iter().any(|k| k["id"] == key_id.as_str()),
        "(b) the recorded key is in the repository"
    );
    assert!(
        config.backups.iter().any(|b| b.destination_id == dest.id),
        "the backup is saved on the destination"
    );
    let kit = fs::read_to_string(&kit_file).expect("read the kit file");
    assert!(
        opens(&rig.variant.bin, &repo, kit_passphrase(&kit), &work),
        "AC-M6-02-3 (a) the saved kit opens the repository"
    );
    let in_source = source.join("kit.txt");
    assert!(
        in_source.exists(),
        "AC-M6-03-5 (a) kit file is written inside the chosen source"
    );
    let in_source_mode = fs::metadata(&in_source)
        .expect("stat in-source kit file")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(
        in_source_mode, 0o600,
        "AC-M6-03-5 (a) / AC-M6-03-8 (a) in-source kit file has mode 0600"
    );
    let in_source_kit = fs::read_to_string(&in_source).expect("read in-source kit file");
    assert!(
        opens(
            &rig.variant.bin,
            &repo,
            kit_passphrase(&in_source_kit),
            &work
        ),
        "AC-M6-03-5 (a) the in-source kit file opens the repository"
    );
    rig.daemon.stop();
}

#[test]
fn ac_m6_02_1_first_backup_wizard_activates_the_kit() {
    run_isolated_test(
        "ac_m6_02_1_first_backup_wizard_activates_the_kit",
        "KESTIC_M6_02B_GUI_ONBOARDING_INNER",
        |root| run_onboarding_kit_smoke(root, ("narrow", "de")),
    );
}

/// AC-M6-03-5 (c): English wide onboarding smoke covering Warning (inside source), Error
/// (non-local URL and existing file) and Positive (outside source) banners on `RecoveryKitSheet`.
#[test]
fn ac_m6_03_5_kit_export_warning_in_english_wide_onboarding() {
    run_isolated_test(
        "ac_m6_03_5_kit_export_warning_in_english_wide_onboarding",
        "KESTIC_M6_03_5_GUI_ONBOARDING_EN_INNER",
        |root| run_onboarding_kit_smoke(root, ("wide", "en")),
    );
}

/// Issue #388: «Save to Removable Media…» in the onboarding kit step and on `RecoveryKitPage`
/// lists mounted removable drives from the UDisks2 fake (excluding internal drives), writes
/// `kestic-recovery-kit.txt` with mode 0600 and read-back verification, suggests unmounting, and
/// refuses to overwrite an existing file (wide EN and narrow DE).
#[test]
fn issue_388_save_kit_to_removable_media_in_onboarding_and_kit_page() {
    run_isolated_test(
        "issue_388_save_kit_to_removable_media_in_onboarding_and_kit_page",
        "KESTIC_ISSUE_388_KIT_MEDIA_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let udisks = FakeUDisks2Handle::start();
            let work = root.join("kit-media-work");
            let usb1 = work.join("usb-1");
            let usb2 = work.join("usb-2");
            let internal = work.join("internal-nvme");
            fs::create_dir_all(&usb1).expect("usb1");
            fs::create_dir_all(&usb2).expect("usb2");
            fs::create_dir_all(&internal).expect("internal");

            udisks.add_filesystem(FakeUDisks2Filesystem {
                device_name: "sdb1".to_string(),
                label: "USB-Kit-1".to_string(),
                uuid: "1111-1111".to_string(),
                mount_points: vec![usb1.to_string_lossy().into_owned()],
                drive_name: "usb_drive_1".to_string(),
                size_bytes: 16_000_000_000,
                removable: true,
                connection_bus: "usb".to_string(),
            });
            udisks.add_filesystem(FakeUDisks2Filesystem {
                device_name: "sdc1".to_string(),
                label: "USB-Kit-2".to_string(),
                uuid: "2222-2222".to_string(),
                mount_points: vec![usb2.to_string_lossy().into_owned()],
                drive_name: "usb_drive_2".to_string(),
                size_bytes: 32_000_000_000,
                removable: true,
                connection_bus: "usb".to_string(),
            });
            udisks.add_filesystem(FakeUDisks2Filesystem {
                device_name: "nvme0n1p1".to_string(),
                label: "Internal-NVMe".to_string(),
                uuid: "9999-9999".to_string(),
                mount_points: vec![internal.to_string_lossy().into_owned()],
                drive_name: "nvme_drive".to_string(),
                size_bytes: 512_000_000_000,
                removable: false,
                connection_bus: "nvme".to_string(),
            });

            let rig = M3Rig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let nas = rig.add_destination("NAS", |_| {});
            let source = kestic_test_support::gui::IsolatedEnv::adopt(root).home;

            for (index, layout_lang) in [("wide", "en"), ("narrow", "de")].into_iter().enumerate() {
                let repo = work.join(format!("repo-{index}"));
                fs::create_dir_all(&repo).expect("repo");
                let password = strong_password();
                let kit1 = usb1.join("kestic-recovery-kit.txt");
                let kit2 = usb2.join("kestic-recovery-kit.txt");
                let _ = fs::remove_file(&kit1);
                let _ = fs::remove_file(&kit2);

                smoke(
                    root,
                    "m6-kit-removable-media",
                    layout_lang,
                    &[
                        ("KESTIC_SMOKE_DEST_ID", nas.id.as_str()),
                        ("KESTIC_SMOKE_DEST_NAME", &format!("Disk {index}")),
                        ("KESTIC_SMOKE_SOURCE", &source.to_string_lossy()),
                        ("KESTIC_SMOKE_FOLDER", &repo.to_string_lossy()),
                        ("KESTIC_SMOKE_NEW_PASSWORD", password.as_str()),
                    ],
                );

                for kit_path in [&kit1, &kit2] {
                    assert!(
                        kit_path.exists(),
                        "kit file written: {}",
                        kit_path.display()
                    );
                    let mode = fs::metadata(kit_path).expect("meta").permissions().mode() & 0o777;
                    assert_eq!(mode, 0o600, "kit file on removable media has mode 0600");
                    let text = fs::read_to_string(kit_path).expect("read kit file");
                    assert!(
                        !kit_passphrase(&text).is_empty(),
                        "kit file contains recovery passphrase"
                    );
                }
            }
            rig.daemon.stop();
        },
    );
}
