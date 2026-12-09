// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S59 offscreen GUI smoke tests: restore preview warns about mounts below the paths the
//! restore writes into without blocking «Restore Now». English and German.

use crate::common;

use common::m3::{M3Rig, StdFakes, backup_summary, latest_variant, wait_for_state};
use common::run_isolated_test;
use kestic_core::model::{RunConditions, RunStatus};
use kestic_core::mount::{FakeMountInspector, FakeMountState};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use std::collections::HashMap;
use std::fs;
use std::sync::Arc;
use std::time::Duration;
use time::macros::datetime;

#[test]
fn ac_m6_59_2_and_3_restore_dialog_mount_warning() {
    run_isolated_test(
        "ac_m6_59_2_and_3_restore_dialog_mount_warning",
        "KESTIC_M6_59_INNER",
        |root| {
            let fakes = StdFakes::start();
            let mounts = Arc::new(FakeMountInspector::new(FakeMountState {
                mountinfo: String::new(),
                device_uuids: HashMap::new(),
                empty_dirs: HashMap::new(),
            }));
            let mounts_for_rig = Arc::clone(&mounts);
            let rig = M3Rig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 10:00:00 UTC),
                move |o| {
                    o.enable_scheduler = false;
                    o.mount_inspector = Some(mounts_for_rig);
                },
            );
            let dest = rig.add_destination("NAS", |_| {});
            let home = rig.add_backup_to(&dest, "Home", |b| {
                b.run_conditions = RunConditions {
                    require_ac_power: false,
                    require_network: false,
                    ..RunConditions::default()
                };
            });
            let docs_dir = home.source.path.join("docs");
            let nas_dir = docs_dir.join("nas");
            fs::create_dir_all(&nas_dir).expect("create docs/nas dir");
            fs::write(docs_dir.join("readme.txt"), "kestic").expect("write readme");
            fs::write(nas_dir.join("photo.jpg"), "kestic").expect("write photo");

            let resolved_nas = fs::canonicalize(&nas_dir).unwrap_or(nas_dir);
            let resolved_outside = root.join("outside-mount");
            mounts.update(|st| {
                st.mountinfo = format!(
                    "25 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw\n\
                     101 25 0:45 / {} rw,relatime - nfs4 nas:/share rw\n\
                     102 25 8:17 / {} rw,relatime - ext4 /dev/sdb1 rw\n",
                    resolved_nas.display(),
                    resolved_outside.display(),
                );
            });

            rig.daemon
                .client
                .start_backup(home.id.as_str())
                .expect("start Home");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(30),
                "Home ran",
                |s| {
                    let summary = backup_summary(s, &home.id);
                    summary.active_run.is_none()
                        && summary
                            .last_run
                            .as_ref()
                            .is_some_and(|run| run.status() == RunStatus::Ok)
                },
            );

            let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let kestic_bin = common::find_kestic_binary();
            for (layout, lang) in [("wide", "en"), ("wide", "de")] {
                kestic_test_support::gui::SmokeContext {
                    kestic_bin: &kestic_bin,
                    iso: &iso,
                    dbus_addr: &dbus_addr,
                }
                .run_with_env(
                    "m4-restore-mount-warning",
                    layout,
                    lang,
                    &format!("target/smoke-artifacts/m6-restore-mount-warning-{layout}-{lang}.png"),
                    &[],
                    &[],
                );
            }
            drop(fakes);
            rig.daemon.stop();
        },
    );
}
