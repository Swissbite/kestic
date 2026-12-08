// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S31 offscreen GUI smoke tests against an in-process daemon on an isolated session bus:
//! the folder dialogs open at the chosen drive or at the current value, else in the home folder.

use crate::common;

use common::fakes::{FakeUDisks2Filesystem, FakeUDisks2Handle};
use common::m3::{FakeSetup, M3Rig, StdFakes, latest_variant};
use common::run_isolated_test;
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use std::fs;
use std::path::Path;
use time::macros::datetime;

fn rig(root: &Path) -> M3Rig {
    M3Rig::start_on(
        root,
        &latest_variant(),
        "",
        KESTIC_BUS_NAME,
        datetime!(2026-12-01 10:00:00 UTC),
        |_| {},
    )
}

fn smoke(root: &Path, scene: &str, layout: &str, lang: &str, env: &[(&str, &str)]) {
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

/// AC-M6-31-1: with the removable drive of the UDisks2 fake chosen in «External Drive / USB»,
/// «Choose» opens the folder dialog (a) at the mount point of the drive; (b) on the edit page of
/// a local destination at its current path. The C++ scene reads `currentFolder` of the dialog;
/// screenshots of the form with the chosen drive in English and German, wide and narrow.
#[test]
fn ac_m6_31_1_folder_dialog_starts_on_the_drive() {
    run_isolated_test(
        "ac_m6_31_1_folder_dialog_starts_on_the_drive",
        "KESTIC_M6_31_1_INNER",
        |root| {
            let mount = root.join("media").join("USB-Disk");
            fs::create_dir_all(&mount).expect("mkdir mount point");
            let udisks = FakeUDisks2Handle::start();
            udisks.add_filesystem(FakeUDisks2Filesystem {
                device_name: "sdb1".to_string(),
                label: "USB-Disk".to_string(),
                uuid: "uuid-sdb1".to_string(),
                mount_points: vec![mount.to_string_lossy().into_owned()],
                drive_name: "drive_sdb1".to_string(),
                size_bytes: 64_000_000_000,
                removable: true,
                connection_bus: "usb".to_string(),
            });
            let _fakes = StdFakes::start_with(FakeSetup::default());
            let rig = rig(root);
            let repo = root.join("Backups 2026").join("repo");
            let (dest, _) = common::m3::add_local_destination(
                &rig.daemon.client,
                &rig.variant.bin,
                &repo,
                "Disk",
                |_| {},
            );
            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                smoke(
                    root,
                    "m6-form-folder-drive",
                    layout,
                    lang,
                    &[
                        ("KESTIC_SMOKE_DRIVE_MOUNT", &mount.to_string_lossy()),
                        ("KESTIC_SMOKE_DEST_ID", dest.id.as_str()),
                        ("KESTIC_SMOKE_DEST_PATH", &repo.to_string_lossy()),
                    ],
                );
            }
            rig.daemon.stop();
        },
    );
}

/// AC-M6-31-2: the folder dialogs of the «Folder» destination, of the source folder in «New
/// Backup» and on the source page of a backup open (a) at the current value when one is set
/// (also a folder with a blank in its name), else in the home folder. The C++ scene empties and
/// fills each field and reads `currentFolder` of the dialog; screenshots of the source page.
#[test]
fn ac_m6_31_2_folder_dialog_starts_at_the_current_value() {
    run_isolated_test(
        "ac_m6_31_2_folder_dialog_starts_at_the_current_value",
        "KESTIC_M6_31_2_INNER",
        |root| {
            let _fakes = StdFakes::start_with(FakeSetup::default());
            let rig = rig(root);
            let (dest, _) = common::m3::add_local_destination(
                &rig.daemon.client,
                &rig.variant.bin,
                &root.join("repo"),
                "Disk",
                |_| {},
            );
            let source = root.join("src");
            let backup = common::m3::add_folder_backup(
                &rig.daemon.client,
                &source,
                &dest.id,
                "Docs",
                |_| {},
            );
            let folder = root.join("Fotos 2026");
            fs::create_dir_all(&folder).expect("mkdir folder");
            for (layout, lang) in [("wide", "en"), ("wide", "de"), ("narrow", "en")] {
                smoke(
                    root,
                    "m6-form-folder-current",
                    layout,
                    lang,
                    &[
                        ("KESTIC_SMOKE_FOLDER", &folder.to_string_lossy()),
                        ("KESTIC_SMOKE_BACKUP_ID", backup.id.as_str()),
                        ("KESTIC_SMOKE_SOURCE", &source.to_string_lossy()),
                    ],
                );
            }
            rig.daemon.stop();
        },
    );
}
