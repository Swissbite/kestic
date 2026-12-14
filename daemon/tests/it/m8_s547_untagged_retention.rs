// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Integration tests for Issue #547 (Part 1): Opt-in untagged/custom-tag destination retention.

use crate::common::m3::{M3Rig, StdFakes, latest_variant, wait_for_state};
use crate::common::run_isolated_test;
use kestic_core::model::{RunStatus, UntaggedRetentionConfig};
use kestic_core::retention::{KeepCount, RetentionPolicy};
use kestic_daemon::dbus_api::KesticClient;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

const START: OffsetDateTime = datetime!(2026-12-10 09:00:00 UTC);
const TIMEOUT: Duration = Duration::from_secs(90);

fn wait_for_run_finished(client: &KesticClient, run_id: &str) -> kestic_core::model::Run {
    let st = wait_for_state(client, TIMEOUT, "run finished", |s| {
        s.recent_runs
            .iter()
            .find(|r| r.id().as_str() == run_id)
            .is_some_and(|r| !matches!(r.status(), RunStatus::Pending | RunStatus::Running))
    });
    st.recent_runs
        .into_iter()
        .find(|r| r.id().as_str() == run_id)
        .expect("run present")
}

fn create_untagged_snapshot(
    restic: &Path,
    repo: &Path,
    password: &str,
    source: &Path,
    time_str: &str,
) {
    let out = Command::new(restic)
        .env("RESTIC_REPOSITORY", repo)
        .env("RESTIC_PASSWORD", password)
        .args([
            "backup",
            source.to_str().expect("utf8 path"),
            "--host",
            "legacy-host",
            "--time",
            time_str,
        ])
        .output()
        .expect("run restic backup");
    assert!(
        out.status.success(),
        "raw restic backup failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn ac_m8_547_3_maintenance_untagged_retention_and_kestic_protection() {
    run_isolated_test(
        "ac_m8_547_3_maintenance_untagged_retention_and_kestic_protection",
        "KESTIC_M8_547_3_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "docs", START, |_| {});
            let fx = rig.add_backup("Home", |_| {});
            let client = &rig.daemon.client;
            let dest_id = fx.dest.id.as_str();
            let restic_bin = &rig.variant.bin;

            // Create 1 Kestic backup snapshot + explicit kestic-meta snapshot.
            let run_id = client.start_backup(fx.backup.id.as_str()).expect("backup");
            let b_run = wait_for_run_finished(client, &run_id);
            assert_eq!(b_run.status(), RunStatus::Ok);

            let meta_src = root.join("meta-src");
            fs::create_dir_all(&meta_src).expect("mkdir meta");
            fs::write(meta_src.join("meta.json"), b"{}").expect("write meta");
            let meta_tag = format!("kestic-meta:{}", fx.backup.id.as_str());
            let meta_out = Command::new(restic_bin)
                .env("RESTIC_REPOSITORY", &fx.repo_dir)
                .env("RESTIC_PASSWORD", &fx.password)
                .args([
                    "backup",
                    meta_src.to_str().expect("utf8 path"),
                    "--host",
                    "legacy-host",
                    "--tag",
                    &meta_tag,
                ])
                .output()
                .expect("create meta snap");
            assert!(meta_out.status.success());

            let legacy_src = root.join("legacy-src");
            fs::create_dir_all(&legacy_src).expect("mkdir");

            // Create 3 untagged snapshots in the same repo with the same host & path.
            fs::write(legacy_src.join("a.txt"), b"v1").expect("write");
            create_untagged_snapshot(
                restic_bin,
                &fx.repo_dir,
                &fx.password,
                &legacy_src,
                "2026-11-01 10:00:00",
            );
            fs::write(legacy_src.join("a.txt"), b"v2").expect("write");
            create_untagged_snapshot(
                restic_bin,
                &fx.repo_dir,
                &fx.password,
                &legacy_src,
                "2026-11-02 10:00:00",
            );
            fs::write(legacy_src.join("a.txt"), b"v3").expect("write");
            create_untagged_snapshot(
                restic_bin,
                &fx.repo_dir,
                &fx.password,
                &legacy_src,
                "2026-11-03 10:00:00",
            );

            // (a) Default disabled: maintenance leaves all 3 untagged snapshots untouched.
            let m1 = client
                .run_destination_maintenance(dest_id)
                .expect("maint disabled");
            let m1_run = wait_for_run_finished(client, &m1);
            assert_eq!(m1_run.status(), RunStatus::Ok);
            let listed_before = client
                .list_destination_snapshots(dest_id)
                .expect("list before");
            assert_eq!(listed_before.unassigned.len(), 3);

            // (b) Enable opt-in untagged retention with keep_last = 1.
            let cfg = UntaggedRetentionConfig {
                enabled: true,
                tag_filter: None,
                policy: RetentionPolicy {
                    keep_last: Some(KeepCount::Count(1)),
                    ..RetentionPolicy::empty()
                },
            };
            client
                .update_destination_untagged_retention(dest_id, &cfg)
                .expect("enable untagged retention");

            let m2 = client
                .run_destination_maintenance(dest_id)
                .expect("maint enabled");
            let m2_run = wait_for_run_finished(client, &m2);
            assert_eq!(m2_run.status(), RunStatus::Ok);

            // (c) Only 1 untagged snapshot remains; Kestic backup snapshot AND kestic-meta:*
            // snapshots remain untouched in the repository.
            let listed_after = client
                .list_destination_snapshots(dest_id)
                .expect("list after");
            assert_eq!(listed_after.unassigned.len(), 1);
            let backup_snaps = client
                .list_backup_snapshots(fx.backup.id.as_str())
                .expect("backup snaps");
            assert_eq!(backup_snaps.current_snapshots.len(), 1);

            let raw_out = Command::new(restic_bin)
                .env("RESTIC_REPOSITORY", &fx.repo_dir)
                .env("RESTIC_PASSWORD", &fx.password)
                .args(["snapshots", "--json"])
                .output()
                .expect("raw restic snapshots");
            assert!(raw_out.status.success());
            let raw_snaps: Vec<serde_json::Value> =
                serde_json::from_slice(&raw_out.stdout).expect("parse snapshots json");
            let meta_tag = format!("kestic-meta:{}", fx.backup.id.as_str());
            assert!(
                raw_snaps.iter().any(|s| {
                    s["tags"]
                        .as_array()
                        .is_some_and(|t| t.iter().any(|v| v.as_str() == Some(meta_tag.as_str())))
                }),
                "kestic-meta snapshot must remain untouched"
            );
            assert!(
                m2_run
                    .commands()
                    .iter()
                    .any(|c| c.args.windows(2).any(|w| w == ["--group-by", "host,paths"])),
                "maintenance run must record untagged --group-by host,paths forget command"
            );
        },
    );
}
