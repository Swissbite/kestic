// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Integration tests for Issue #547 (Part 2): Guided foreign `kestic:<id>` and orphaned
//! `kestic-meta:<old>` cleanup over D-Bus.

use crate::common::m3::{M3Rig, StdFakes, assert_dbus_error_name, latest_variant, wait_for_state};
use crate::common::run_isolated_test;
use kestic_core::model::RunStatus;
use kestic_daemon::dbus_api::{ForeignCleanupPreviewStatusDto, KesticClient};
use kestic_test_support::wait::poll_within;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

const START: OffsetDateTime = datetime!(2026-12-10 09:00:00 UTC);
const TIMEOUT: Duration = Duration::from_secs(90);

fn wait_for_preview_done(
    client: &KesticClient,
    preview_id: &str,
) -> ForeignCleanupPreviewStatusDto {
    poll_within(TIMEOUT, &format!("preview {preview_id} finished"), || {
        let st = client
            .get_foreign_cleanup_preview_status(preview_id)
            .expect("GetForeignCleanupPreviewStatus");
        (st.state != "running").then_some(st)
    })
}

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

fn create_tagged_snapshot(
    restic: &Path,
    repo: &Path,
    password: &str,
    source: &Path,
    host: &str,
    tag: &str,
) {
    let out = Command::new(restic)
        .env("RESTIC_REPOSITORY", repo)
        .env("RESTIC_PASSWORD", password)
        .args([
            "backup",
            source.to_str().expect("utf8 path"),
            "--host",
            host,
            "--tag",
            tag,
        ])
        .output()
        .expect("run restic backup");
    assert!(
        out.status.success(),
        "raw restic backup failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn assert_read_only_rejected(
    client: &KesticClient,
    restic_bin: &Path,
    root: &Path,
    password: &str,
    selected_foreign: &[String],
) {
    let ro_dir = root.join("ro-repo");
    fs::create_dir_all(&ro_dir).expect("mkdir ro");
    let init_ro = Command::new(restic_bin)
        .env("RESTIC_REPOSITORY", &ro_dir)
        .env("RESTIC_PASSWORD", password)
        .args(["init"])
        .output()
        .expect("init ro");
    assert!(init_ro.status.success());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        for sub in ["", "locks", "data", "index", "keys", "snapshots"] {
            let p = if sub.is_empty() {
                ro_dir.clone()
            } else {
                ro_dir.join(sub)
            };
            if p.exists() {
                fs::set_permissions(&p, fs::Permissions::from_mode(0o555)).expect("chmod ro");
            }
        }
    }
    let ro_dest_id = kestic_core::model::DestinationId::parse("destrooo").unwrap();
    let ro_dest = kestic_core::model::Destination {
        id: ro_dest_id.clone(),
        name: "RO".to_string(),
        kind: kestic_core::model::DestinationKind::Local {
            path: ro_dir.clone(),
        },
        secrets: kestic_core::model::DestinationSecretRefs::for_destination(
            &ro_dest_id,
            &kestic_core::model::DestinationKind::Local { path: ro_dir },
        ),
        recovery_kit: None,
        daily_key_pending_removal: None,
        read_only: false,
        password_via_env: false,
        maintenance: Default::default(),
        untagged_retention: Default::default(),
    };
    let connected_ro = client
        .connect_destination(&ro_dest, password, &Default::default(), true)
        .expect("connect ro");
    assert!(connected_ro.read_only);
    let err_ro_preview = client
        .start_foreign_cleanup_preview(connected_ro.destination_id.as_str(), selected_foreign, &[])
        .unwrap_err();
    assert_dbus_error_name(
        &err_ro_preview,
        "net.daester.Kestic.Error.ReadOnlyDestination",
    );
    let err_ro_exec = client
        .execute_foreign_cleanup(
            connected_ro.destination_id.as_str(),
            selected_foreign,
            &[],
            "any",
        )
        .unwrap_err();
    assert_dbus_error_name(&err_ro_exec, "net.daester.Kestic.Error.ReadOnlyDestination");
}

#[test]
fn ac_m8_547_5_dbus_foreign_cleanup_preview_and_execute() {
    run_isolated_test(
        "ac_m8_547_5_dbus_foreign_cleanup_preview_and_execute",
        "KESTIC_M8_547_5_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = M3Rig::start(root, &latest_variant(), "docs", START, |_| {});
            let fx = rig.add_backup("Home", |_| {});
            let client = &rig.daemon.client;
            let dest_id = fx.dest.id.as_str();
            let restic_bin = &rig.variant.bin;

            // Configured backup snapshot.
            let b_run_id = client.start_backup(fx.backup.id.as_str()).expect("backup");
            assert_eq!(
                wait_for_run_finished(client, &b_run_id).status(),
                RunStatus::Ok
            );

            // Foreign backup `foraaaaa` (2 data snapshots + 1 meta snapshot).
            let foreign_src = root.join("foreign-src");
            fs::create_dir_all(&foreign_src).expect("mkdir");
            fs::write(foreign_src.join("f.txt"), b"foreign1").expect("write");
            create_tagged_snapshot(
                restic_bin,
                &fx.repo_dir,
                &fx.password,
                &foreign_src,
                "other-laptop",
                "kestic:foraaaaa",
            );
            fs::write(foreign_src.join("f.txt"), b"foreign2").expect("write");
            create_tagged_snapshot(
                restic_bin,
                &fx.repo_dir,
                &fx.password,
                &foreign_src,
                "other-laptop",
                "kestic:foraaaaa",
            );
            create_tagged_snapshot(
                restic_bin,
                &fx.repo_dir,
                &fx.password,
                &foreign_src,
                "other-laptop",
                "kestic-meta:foraaaaa",
            );

            // (a) Inventory & Preview show foreign backup ID, hostname, and snapshot count.
            let inv = client
                .get_foreign_cleanup_inventory(dest_id)
                .expect("inventory");
            assert_eq!(inv.foreign_backups.len(), 1);
            assert_eq!(inv.foreign_backups[0].backup_id, "foraaaaa");
            assert_eq!(inv.foreign_backups[0].hostnames, vec!["other-laptop"]);
            assert_eq!(inv.foreign_backups[0].snapshot_count, 2);
            assert_eq!(inv.foreign_backups[0].meta_snapshot_ids.len(), 1);

            let selected_foreign = vec!["foraaaaa".to_string()];
            let selected_meta: Vec<String> = Vec::new();
            let preview_id = client
                .start_foreign_cleanup_preview(dest_id, &selected_foreign, &selected_meta)
                .expect("start preview");
            let preview_st = wait_for_preview_done(client, &preview_id);
            assert_eq!(preview_st.state, "done");
            let preview = preview_st.result.expect("preview result");
            assert_eq!(preview.total_snapshot_count, 3); // 2 data + 1 meta
            assert_eq!(preview.selected_foreign_backups.len(), 1);
            assert_eq!(preview.selected_foreign_backups[0].backup_id, "foraaaaa");
            assert_eq!(
                preview.selected_foreign_backups[0].hostnames,
                vec!["other-laptop"]
            );
            assert!(preview.estimated_freed_bytes.is_some());

            // (b) Execution without valid preview_id or with mismatched selection is rejected.
            let err = client
                .execute_foreign_cleanup(dest_id, &selected_foreign, &selected_meta, "bad-id")
                .unwrap_err();
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.PreviewRequired");
            let err_mismatch = client
                .execute_foreign_cleanup(
                    dest_id,
                    &["other111".to_string()],
                    &selected_meta,
                    &preview_id,
                )
                .unwrap_err();
            assert_dbus_error_name(&err_mismatch, "net.daester.Kestic.Error.PreviewRequired");

            // Execute with valid preview_id deletes foreign data + meta snapshots, leaves own backup.
            let run_id = client
                .execute_foreign_cleanup(dest_id, &selected_foreign, &selected_meta, &preview_id)
                .expect("execute foreign cleanup");
            let run = wait_for_run_finished(client, &run_id);
            assert_eq!(run.status(), RunStatus::Ok);
            let stats = run.maintenance().expect("maintenance stats");
            assert!(stats.pruned, "prune must be recorded in MaintenanceStats");

            // Reusing consumed preview_id is rejected.
            let err_reuse = client
                .execute_foreign_cleanup(dest_id, &selected_foreign, &selected_meta, &preview_id)
                .unwrap_err();
            assert_dbus_error_name(&err_reuse, "net.daester.Kestic.Error.PreviewRequired");

            let inv_after = client
                .get_foreign_cleanup_inventory(dest_id)
                .expect("inventory after");
            assert!(inv_after.foreign_backups.is_empty());

            let backup_snaps = client
                .list_backup_snapshots(fx.backup.id.as_str())
                .expect("own backup snaps");
            assert_eq!(backup_snaps.current_snapshots.len(), 1);

            // Read-only destination rejects StartForeignCleanupPreview and ExecuteForeignCleanup.
            assert_read_only_rejected(client, restic_bin, root, &fx.password, &selected_foreign);
        },
    );
}
