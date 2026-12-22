// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Issue #708 offscreen GUI smoke test: USB plug-in backup schedule UI (`OnConnect`, cooldown,
//! unplugged N-day reminder), calm unplugged status, and «Safely Remove» eject affordance across
//! EN/DE and wide/narrow layouts.

use crate::common;
use common::fakes::{FakeUDisks2Filesystem, FakeUDisks2Handle};
use common::{find_kestic_binary, run_isolated_test};
use kestic_core::model::{Backup, Destination, DestinationKind, Schedule, Source};
use kestic_daemon::dbus_api::BackendSecrets;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::path::Path;
use std::time::Duration;
use time::macros::datetime;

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

                let smoke_rig = common::rigs::GuiSmokeRig::start_with(
                    &sub_root,
                    datetime!(2026-12-22 10:00:00 UTC),
                    |o| o.enable_scheduler = false,
                );

                // Standard non-removable backup ("Home").
                let _nas_fx = smoke_rig.rig.add_backup("Home", |_| {});

                // Removable USB destination ("USB-Disk") + backup ("Photos") with one completed Ok run.
                let usb_dest = Destination::new(
                    "USB-Disk",
                    DestinationKind::Local {
                        path: usb_repo.clone(),
                    },
                )
                .expect("usb dest");
                let usb_dest_id = usb_dest.id.clone();
                smoke_rig
                    .rig
                    .daemon
                    .client
                    .add_destination(
                        &usb_dest,
                        "init",
                        "test-usb-pw-708",
                        &BackendSecrets::default(),
                    )
                    .expect("add usb destination");

                let mut usb_backup =
                    Backup::new("Photos", Source::folder(&usb_src), usb_dest_id.clone())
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
                            .is_some_and(|r| r.status() == kestic_core::model::RunStatus::Ok)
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
