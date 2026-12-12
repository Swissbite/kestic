// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Issue #573 offscreen GUI smoke test: unifying snapshot lists (Option A).
//!
//! Verifies across wide/narrow and EN/DE:
//! - (a) Return and click on «Show All Snapshots» in `BackupDetailPage` switches to the Restore
//!   tab with the matching backup selected, `RestoreSnapshotsPage` active and focused, and full
//!   actions (including Delete… from #385).
//! - (c) `guardDirtyNavigation` blocks tab switch when an editor is dirty, narrow mode pops back
//!   to `RestorePage` on Esc, error/help action works on `RestoreSnapshotsPage`, and opening the
//!   second backup directly never double-loads the first backup's snapshots (`firstRestoreId`).

use crate::common;
use common::m3::{M3Rig, StdFakes, latest_variant, wait_for_state};
use common::{find_kestic_binary, run_isolated_test};
use kestic_core::model::RunStatus;
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use std::fs;
use std::time::Duration;
use time::macros::datetime;

#[test]
fn m7_s573_unify_snapshots_smoke() {
    run_isolated_test(
        "m7_s573_unify_snapshots_smoke",
        "KESTIC_M7_573_GUI_INNER",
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
                    datetime!(2026-12-12 10:00:00 UTC),
                    |o| o.enable_scheduler = false,
                );
                let alpha = rig.add_backup("Alpha", |_| {});
                let beta = rig.add_backup("Beta", |_| {});
                let broken = rig.add_backup("Broken", |_| {});
                let client = &rig.daemon.client;

                for (fx, name, bytes) in [
                    (&alpha, "alpha.txt", b"ALPHA".as_slice()),
                    (&beta, "beta.txt", b"BETA".as_slice()),
                ] {
                    fs::write(fx.src_dir.join(name), bytes).unwrap();
                    let run_id = client.start_backup(&fx.backup_id_str).expect("StartBackup");
                    wait_for_state(client, Duration::from_secs(30), "backup ok", |s| {
                        s.recent_runs
                            .iter()
                            .find(|r| r.id().as_str() == run_id)
                            .is_some_and(|r| r.status() == RunStatus::Ok)
                    });
                }

                // Removing keys from Broken's repo causes `ListBackupSnapshots` to fail with a
                // known error kind (`wrong_password`), exercising `restoreSnapshotsHelpAction`.
                fs::remove_dir_all(broken.repo_dir.join("keys")).expect("remove keys");

                // Clear wrapper log so only calls triggered during the GUI scene are recorded.
                fs::write(&rig.wrapper.log, "").expect("clear wrapper log");

                let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated bus");
                let scene = "m7-s573-unify-snapshots";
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
                    &[
                        ("KESTIC_SMOKE_BETA_ID", beta.backup_id_str.as_str()),
                        ("KESTIC_SMOKE_BROKEN_ID", broken.backup_id_str.as_str()),
                    ],
                );

                // AC (c): switching from BackupDetailPage directly to Beta must load Beta's
                // snapshots without double-loading Alpha (`firstRestoreId`) first.
                let snap_calls = rig.wrapper.of('S', "snapshots");
                let beta_tag = format!("kestic:{}", beta.backup_id_str);
                let alpha_tag = format!("kestic:{}", alpha.backup_id_str);
                assert!(
                    snap_calls.iter().any(|e| e.detail.contains(&beta_tag)),
                    "{layout}-{lang}: expected ListBackupSnapshots for Beta ({beta_tag}); calls: {snap_calls:?}"
                );
                assert!(
                    !snap_calls.iter().any(|e| e.detail.contains(&alpha_tag)),
                    "{layout}-{lang}: must not double-load firstRestoreId Alpha ({alpha_tag}); calls: {snap_calls:?}"
                );

                rig.daemon.stop();
            }
        },
    );
}
