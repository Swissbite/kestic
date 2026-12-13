// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Issue #574 offscreen GUI smoke test:
//! - (a) Top-level navigation tab and breadcrumb root use «Snapshots» in EN/DE without two-line
//!   wrapping at narrow width (`26 gridUnit`).
//! - (b) `BackupDetailPage` loads up to 2 recent snapshots asynchronously, opens `RestoreBrowsePage`
//!   directly (`Snapshots › <Backup> › <Date>`) on click, caches per `backupId`, and falls back
//!   silently to only `Show all snapshots ›` on error/offline.

use crate::common;
use common::m3::{M3Rig, StdFakes, latest_variant, wait_for_state};
use common::{find_kestic_binary, run_isolated_test};
use kestic_core::model::{KeepCount, RunStatus};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use std::fs;
use std::time::Duration;
use time::macros::datetime;

#[test]
fn m8_s574_snapshots_tab_and_backup_preview() {
    run_isolated_test(
        "m8_s574_snapshots_tab_and_backup_preview",
        "KESTIC_M8_574_GUI_INNER",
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
                let _fakes = StdFakes::start();
                let rig = M3Rig::start_on(
                    &sub_root,
                    &variant,
                    "",
                    KESTIC_BUS_NAME,
                    datetime!(2026-12-13 10:00:00 UTC),
                    |o| o.enable_scheduler = false,
                );
                let alpha = rig.add_backup("Alpha", |b| {
                    b.retention.keep_last = Some(KeepCount::Unlimited);
                });
                let offline = rig.add_backup("Offline", |_| {});
                let client = &rig.daemon.client;

                for (name, bytes) in [
                    ("a.bin", b"AAA".as_slice()),
                    ("b.bin", b"BBB".as_slice()),
                    ("c.bin", b"CCC".as_slice()),
                ] {
                    fs::write(alpha.src_dir.join(name), bytes).unwrap();
                    let run_id = client
                        .start_backup(&alpha.backup_id_str)
                        .expect("StartBackup");
                    wait_for_state(client, Duration::from_secs(30), "backup ok", |s| {
                        s.recent_runs
                            .iter()
                            .find(|r| r.id().as_str() == run_id)
                            .is_some_and(|r| r.status() == RunStatus::Ok)
                    });
                }

                // Give Offline 1 real snapshot before removing its repository so fallback is
                // genuinely due to the offline/broken repository rather than 0 snapshots.
                fs::write(offline.src_dir.join("off.bin"), b"OFF").unwrap();
                let off_run_id = client
                    .start_backup(&offline.backup_id_str)
                    .expect("StartBackup Offline");
                wait_for_state(client, Duration::from_secs(30), "offline backup ok", |s| {
                    s.recent_runs
                        .iter()
                        .find(|r| r.id().as_str() == off_run_id)
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                });
                fs::remove_dir_all(&offline.repo_dir).expect("remove offline repo");

                // Hold `snapshots` so the smoke scene can observe the calm loading state before
                // releasing it.
                rig.wrapper.hold("snapshots");
                let hold_marker = format!("{}.snapshots", rig.wrapper.hold.display());
                let alpha_tag = format!("kestic:{}", alpha.backup_id_str);
                let before_alpha_calls = rig
                    .wrapper
                    .of('S', "snapshots")
                    .into_iter()
                    .filter(|inv| inv.detail.contains(&alpha_tag))
                    .count();

                let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated bus");
                let scene = "m8-s574-snapshots-preview";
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
                    &[("KESTIC_SMOKE_HOLD_SNAPSHOTS", hold_marker.as_str())],
                );

                // Alpha was opened twice in BackupDetailPage (cached on 2nd visit) and once via
                // openBackupSnapshotBrowser -> RestoreSnapshotsPage, so Alpha's tag sees
                // exactly 2 `restic snapshots` calls during the smoke run (1 preview + 1 full list).
                let after_alpha_calls: Vec<_> = rig
                    .wrapper
                    .of('S', "snapshots")
                    .into_iter()
                    .filter(|inv| inv.detail.contains(&alpha_tag))
                    .collect();
                let alpha_smoke_calls = after_alpha_calls.len() - before_alpha_calls;
                assert_eq!(
                    alpha_smoke_calls, 2,
                    "{layout}-{lang}: expected 1 cached preview + 1 RestoreSnapshotsPage call for Alpha during smoke, got {alpha_smoke_calls}: {after_alpha_calls:?}"
                );
                rig.daemon.stop();
            }
        },
    );
}
