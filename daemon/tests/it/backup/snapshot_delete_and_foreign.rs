// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Integration tests for Issue #385 («Snapshots löschen…»): validation, `--no-lock` preview,
//! atomic `PreviewRequired` guard, `forget <ids>` + `prune` on restic 0.18.0 + latest,
//! `DestinationClaims` concurrency, `CancelRun`, and `append_only` refusal.

use crate::common::daemon_rig::DaemonRig;
use crate::common::fakes::StdFakes;
use crate::common::fixtures::LocalBackupFixture;
use crate::common::isolation::{
    ResticVariant, VersionDependent, latest_variant, restic_variants_all, run_isolated_test,
};
use crate::common::state_wait::{
    assert_dbus_error_name, backup_summary, dest_summary,
    wait_for_run_finished as wait_run_finished, wait_for_state,
};
use kestic_core::model::{Destination, DestinationKind, RunKind, RunStatus, Source};
use kestic_core::retention::{KeepCount, RetentionPolicy};
use kestic_core::schedule::scheduler::PauseDuration;
use kestic_daemon::dbus_api::{
    BackendSecrets, DaemonStateDto, DeleteSnapshotsPreviewStatusDto,
    ForeignCleanupPreviewStatusDto, KesticClient, RestoreOverwrite, RestoreRequest, RestoreTarget,
};
use kestic_i18n::codes::ErrorKind;
use kestic_test_support::password::strong_password;
use kestic_test_support::process::KillOnDrop;
use kestic_test_support::tools::{free_loopback_port, rest_server_binary, wait_listening};
use kestic_test_support::wait::poll_within;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

const START: OffsetDateTime = datetime!(2026-12-09 09:00:00 UTC);
const TIMEOUT: Duration = Duration::from_secs(90);

fn rig(root: &Path, variant: &ResticVariant, base: &str) -> DaemonRig {
    DaemonRig::start(root, variant, base, START, |opts| {
        opts.enable_meta_snapshots = false;
    })
}

fn state(client: &KesticClient) -> DaemonStateDto {
    client.get_state().expect("GetState")
}

fn wait_for_preview_done(
    client: &KesticClient,
    preview_id: &str,
) -> DeleteSnapshotsPreviewStatusDto {
    poll_within(TIMEOUT, &format!("preview {preview_id} finished"), || {
        let st = client
            .get_delete_snapshots_preview_status(preview_id)
            .expect("GetDeleteSnapshotsPreviewStatus");
        (st.state != "running").then_some(st)
    })
}

fn wait_for_run_finished(client: &KesticClient, run_id: &str) -> kestic_core::model::Run {
    wait_run_finished(client, run_id, TIMEOUT)
}

fn run_backup_and_list_ids(
    client: &KesticClient,
    backup_id: &str,
    marker_file: &Path,
    bytes: &[u8],
) -> Vec<String> {
    fs::write(marker_file, bytes).expect("write marker");
    let run_id = client.start_backup(backup_id).expect("StartBackup");
    let run = wait_for_run_finished(client, &run_id);
    assert_eq!(run.status(), RunStatus::Ok, "backup failed: {run:?}");
    let snaps = client
        .list_backup_snapshots(backup_id)
        .expect("ListBackupSnapshots");
    snaps.current_snapshots.into_iter().map(|s| s.id).collect()
}

#[cfg(unix)]
fn chmod_ro(p: &Path) {
    use std::os::unix::fs::PermissionsExt;
    for e in fs::read_dir(p).unwrap() {
        let ep = e.unwrap().path();
        if ep.is_dir() {
            chmod_ro(&ep);
        } else {
            fs::set_permissions(&ep, fs::Permissions::from_mode(0o444)).unwrap();
        }
    }
    fs::set_permissions(p, fs::Permissions::from_mode(0o555)).unwrap();
}

#[cfg(unix)]
fn chmod_rw(p: &Path) {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(p, fs::Permissions::from_mode(0o755)).ok();
    if let Ok(rd) = fs::read_dir(p) {
        for e in rd.flatten() {
            let ep = e.path();
            if ep.is_dir() {
                chmod_rw(&ep);
            } else {
                fs::set_permissions(&ep, fs::Permissions::from_mode(0o644)).ok();
            }
        }
    }
}

fn assert_rejects_invalid_repo_snapshots(
    variant: &ResticVariant,
    r: &DaemonRig,
    fx: &LocalBackupFixture,
    tmp: &Path,
    valid_id: &str,
) {
    let client = &r.daemon.client;
    let dest_id = fx.dest.id.as_str();
    let repo_dir = &fx.repo_dir;
    let password = &fx.password;
    let backup_id = fx.backup.id.as_str();
    let foreign_src = tmp.join("foreign_src");
    fs::create_dir_all(&foreign_src).unwrap();
    fs::write(foreign_src.join("f.txt"), b"foreign").unwrap();
    let backup_tag = format!("kestic:{backup_id}");
    for extra_args in [
        vec![],
        vec!["--tag", "kestic:orphaned99"],
        vec!["--tag", "kestic-meta:meta99"],
        vec!["--tag", backup_tag.as_str(), "--tag", "kestic:dual99"],
    ] {
        let mut cmd = Command::new(&variant.bin);
        cmd.arg("backup");
        cmd.args(&extra_args);
        cmd.arg(foreign_src.to_str().unwrap());
        let out = cmd
            .env("RESTIC_REPOSITORY", repo_dir)
            .env("RESTIC_PASSWORD", password)
            .env("RESTIC_CACHE_DIR", tmp.join("rcache"))
            .output()
            .unwrap();
        assert!(out.status.success());
    }

    let raw_out = Command::new(&variant.bin)
        .args(["snapshots", "--json"])
        .env("RESTIC_REPOSITORY", repo_dir)
        .env("RESTIC_PASSWORD", password)
        .env("RESTIC_CACHE_DIR", tmp.join("rcache"))
        .output()
        .expect("raw restic snapshots");
    assert!(raw_out.status.success());
    let raw_snaps: Vec<serde_json::Value> =
        serde_json::from_slice(&raw_out.stdout).expect("parse snapshots json");
    let find_by_tags = |required: &[&str]| -> String {
        raw_snaps
            .iter()
            .find(|s| {
                let tags: Vec<&str> = s["tags"]
                    .as_array()
                    .map_or_default(|a| a.iter().filter_map(serde_json::Value::as_str).collect());
                required.iter().all(|r| tags.contains(r))
            })
            .and_then(|s| s["id"].as_str())
            .map_or_else(
                || panic!("missing snapshot with tags {required:?}: {raw_snaps:?}"),
                str::to_owned,
            )
    };
    let meta_id = find_by_tags(&["kestic-meta:meta99"]);
    let dual_id = find_by_tags(&[backup_tag.as_str(), "kestic:dual99"]);
    let unassigned_id = raw_snaps
        .iter()
        .find(|s| s["tags"].as_array().is_none_or(Vec::is_empty))
        .and_then(|s| s["id"].as_str())
        .map_or_else(
            || panic!("missing untagged snapshot: {raw_snaps:?}"),
            str::to_owned,
        );
    assert_ne!(meta_id, valid_id);
    assert_ne!(dual_id, valid_id);

    let dest_snaps = client
        .list_destination_snapshots(dest_id)
        .expect("ListDestinationSnapshots");
    // Untagged + dual-tagged (no unique Kestic tag) both land in `unassigned`.
    assert_eq!(dest_snaps.unassigned.len(), 2);
    assert_eq!(dest_snaps.orphaned.len(), 1);

    let forget_before = r.wrapper.of('S', "forget").len();
    let prune_before = r.wrapper.of('S', "prune").len();
    let bad_cases = [
        (
            "unassigned",
            vec![unassigned_id],
            "does not belong to a single configured backup",
        ),
        (
            "orphaned",
            vec![dest_snaps.orphaned[0].snapshots[0].id.clone()],
            "does not belong to a single configured backup",
        ),
        ("meta", vec![meta_id.clone()], "metadata snapshot"),
        (
            "dual-tagged",
            vec![dual_id.clone()],
            "does not belong to a single configured backup",
        ),
        ("missing", vec!["0".repeat(64)], "not found on destination"),
        (
            "mixed-meta",
            vec![valid_id.to_owned(), meta_id],
            "metadata snapshot",
        ),
        (
            "mixed-dual",
            vec![valid_id.to_owned(), dual_id],
            "does not belong to a single configured backup",
        ),
        (
            "mixed-missing",
            vec![valid_id.to_owned(), "0".repeat(64)],
            "not found on destination",
        ),
    ];
    for (label, batch, expected_substr) in bad_cases {
        let p = client
            .start_delete_snapshots_preview(dest_id, &batch)
            .expect("preview starts");
        let st = wait_for_preview_done(client, &p);
        assert_eq!(st.state, "error", "{label}: expected error for {st:?}");
        assert_eq!(
            st.error_kind,
            Some(ErrorKind::Unknown),
            "{label}: unexpected error_kind for {st:?}"
        );
        assert!(
            st.error_detail
                .as_deref()
                .is_some_and(|d| d.contains(expected_substr)),
            "{label}: expected error_detail containing {expected_substr:?}, got {:?}",
            st.error_detail
        );
    }
    assert_eq!(
        r.wrapper.of('S', "forget").len(),
        forget_before,
        "rejected delete previews must invoke 0 restic forget calls"
    );
    assert_eq!(
        r.wrapper.of('S', "prune").len(),
        prune_before,
        "rejected delete previews must invoke 0 restic prune calls"
    );
}

/// AC-M7-385-1: rejects invalid/1001/meta/foreign/orphaned/missing IDs, unknown dest (NotFound),
/// read_only (ReadOnlyDestination), supports reassigned backups, and never passes `--unsafe-allow-remove-all`.
#[test]
fn ac_m7_385_1_rejects_invalid_meta_missing_and_readonly() {
    let variant = latest_variant();
    run_isolated_test(
        "ac_m7_385_1_rejects_invalid_meta_missing_and_readonly",
        "KESTIC_M7_385_1_INNER",
        |tmp| {
            let _fakes = StdFakes::start();
            let r = rig(tmp, &variant, "ac1");
            let fx = r.add_backup("Home", |_| {});
            let client = &r.daemon.client;
            let dest_id = fx.dest.id.as_str();

            let ids = run_backup_and_list_ids(
                client,
                &fx.backup_id_str,
                &fx.src_dir.join("a.bin"),
                b"AAA",
            );
            assert_eq!(ids.len(), 1);
            let valid_id = ids[0].clone();

            // Unknown destination -> NotFound.
            let err_nf = client
                .start_delete_snapshots_preview("aaaaaaaa", std::slice::from_ref(&valid_id))
                .unwrap_err();
            assert_dbus_error_name(&err_nf, "net.daester.Kestic.Error.NotFound");

            // Empty list, empty string, uppercase hex, duplicates, leading `-flag`, >1000 IDs.
            let sync_forget_before = r.wrapper.of('S', "forget").len();
            let sync_prune_before = r.wrapper.of('S', "prune").len();
            let too_many: Vec<String> = (0..1001).map(|i| format!("{i:064x}")).collect();
            for bad_batch in [
                vec![],
                vec![String::new()],
                vec!["A".repeat(64)],
                vec![valid_id.clone(), valid_id],
                vec!["-flag".to_string()],
                too_many,
            ] {
                let err_p = client
                    .start_delete_snapshots_preview(dest_id, &bad_batch)
                    .unwrap_err();
                assert_dbus_error_name(&err_p, "net.daester.Kestic.Error.InvalidInput");
                let err_d = client
                    .delete_snapshots(dest_id, &bad_batch, "any")
                    .unwrap_err();
                assert_dbus_error_name(&err_d, "net.daester.Kestic.Error.InvalidInput");
            }
            assert_eq!(
                r.wrapper.of('S', "forget").len(),
                sync_forget_before,
                "synchronous invalid delete batches must invoke 0 restic forget calls"
            );
            assert_eq!(
                r.wrapper.of('S', "prune").len(),
                sync_prune_before,
                "synchronous invalid delete batches must invoke 0 restic prune calls"
            );

            // Foreign, orphaned, metadata, dual-tagged, and mixed batches rejected in preview.
            let valid_for_check = ids[0].clone();
            assert_rejects_invalid_repo_snapshots(&variant, &r, &fx, tmp, &valid_for_check);

            // Read-only destination rejected with ReadOnlyDestination on both preview and delete.
            #[cfg(unix)]
            {
                let tpl = kestic_test_support::repo_template::copy_template_repo(
                    &variant.bin,
                    &tmp.join("ro_repo_2"),
                );
                chmod_ro(&tpl.path);
                let ro_d2 = Destination::new(
                    "RO2",
                    DestinationKind::Local {
                        path: tpl.path.clone(),
                    },
                )
                .unwrap();
                let conn = client
                    .connect_destination(&ro_d2, &tpl.password, &BackendSecrets::default(), true)
                    .unwrap();
                assert!(conn.read_only);
                let ro_id = conn.destination_id;
                let err_ro_p = client
                    .start_delete_snapshots_preview(&ro_id, &["a".repeat(64)])
                    .unwrap_err();
                assert_dbus_error_name(&err_ro_p, "net.daester.Kestic.Error.ReadOnlyDestination");
                let err_ro_d = client
                    .delete_snapshots(&ro_id, &["a".repeat(64)], "")
                    .unwrap_err();
                assert_dbus_error_name(&err_ro_d, "net.daester.Kestic.Error.ReadOnlyDestination");
                chmod_rw(&tpl.path);
            }

            // Reassigned backup: snapshot on previous destination can still be deleted.
            let dest2 = r.add_destination("Dest2", |_| {});
            client
                .reassign_backup(&fx.backup_id_str, dest2.id.as_str())
                .unwrap();
            let snaps_before = client
                .list_backup_snapshots(&fx.backup_id_str)
                .unwrap()
                .previous_destinations;
            assert_eq!(snaps_before.len(), 1);
            let prev_id = snaps_before[0].snapshots[0].id.clone();
            let p_prev = client
                .start_delete_snapshots_preview(dest_id, std::slice::from_ref(&prev_id))
                .unwrap();
            assert_eq!(wait_for_preview_done(client, &p_prev).state, "done");
            let r_prev = client
                .delete_snapshots(dest_id, &[prev_id], &p_prev)
                .unwrap();
            assert_eq!(
                wait_for_run_finished(client, &r_prev).status(),
                RunStatus::Ok
            );

            // Wrapper never saw `--unsafe-allow-remove-all`.
            assert!(
                !r.wrapper
                    .entries()
                    .iter()
                    .any(|e| e.detail.contains("--unsafe-allow-remove-all")),
                "--unsafe-allow-remove-all must never be passed"
            );
            r.daemon.stop();
        },
    );
}

/// AC-M7-385-2: preview works on 0.18.0 + latest, warns when deleting all snapshots of a backup,
/// works during running backup (`--no-lock`), reports `Some(0)` at `0 B`, cancels deterministically,
/// and `DestinationSummaryDto.busy` tracks active runs.
#[test]
fn ac_m7_385_2_preview_estimates_space_warns_last_and_cancels() {
    run_isolated_test(
        "ac_m7_385_2_preview_estimates_space_warns_last_and_cancels",
        "KESTIC_M7_385_2_INNER",
        |tmp| {
            for variant in restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M7-385-2"))
            {
                let sub_tmp = tmp.join(variant.label);
                fs::create_dir_all(&sub_tmp).unwrap();
                let _fakes = StdFakes::start();
                let r = rig(&sub_tmp, &variant, "ac2");
                let fx = r.add_backup("Home", |b| {
                    b.retention = RetentionPolicy::empty();
                    b.retention.keep_last = Some(KeepCount::Unlimited);
                });
                let client = &r.daemon.client;
                let dest_id = fx.dest.id.as_str();

                // Two identical snapshots -> deleting one frees 0 B (`Some(0)`).
                let data1 = vec![0x41u8; 64 * 1024];
                let ids1 = run_backup_and_list_ids(
                    client,
                    &fx.backup_id_str,
                    &fx.src_dir.join("f1.bin"),
                    &data1,
                );
                assert_eq!(ids1.len(), 1);
                let ids2 = run_backup_and_list_ids(
                    client,
                    &fx.backup_id_str,
                    &fx.src_dir.join("f1.bin"),
                    &data1,
                );
                assert_eq!(ids2.len(), 2);

                let st0 = state(client);
                assert!(!dest_summary(&st0, &fx.dest.id).busy);

                // Preview 1 of 2 identical snapshots: small metadata-only reclaim, no warning.
                let p1 = client
                    .start_delete_snapshots_preview(dest_id, std::slice::from_ref(&ids2[1]))
                    .expect("StartDeleteSnapshotsPreview");
                let st1 = wait_for_preview_done(client, &p1);
                assert_eq!(st1.state, "done", "preview failed: {st1:?}");
                let res1 = st1.result.expect("preview result");
                assert_eq!(res1.snapshots.len(), 1);
                assert!(res1.removes_all_for_backups.is_empty());
                assert!(
                    res1.estimated_freed_bytes.is_some_and(|b| b < 65_536),
                    "expected small metadata-only reclaim for shared-content snapshot, got {:?}",
                    res1.estimated_freed_bytes
                );

                // Preview snapshot with unique incompressible 256 KiB payload: estimates substantial reclaim.
                let mut prng: u64 = 0x1234_5678_9ABC_DEF0;
                let big_payload: Vec<u8> = (0..256 * 1024)
                    .map(|_| {
                        prng = prng.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                        (prng >> 56) as u8
                    })
                    .collect();
                let ids3 = run_backup_and_list_ids(
                    client,
                    &fx.backup_id_str,
                    &fx.src_dir.join("big.bin"),
                    &big_payload,
                );
                assert_eq!(ids3.len(), 3);
                let unique_id = ids3
                    .iter()
                    .find(|id| !ids2.contains(id))
                    .expect("new snapshot id")
                    .clone();
                let p_big = client
                    .start_delete_snapshots_preview(dest_id, std::slice::from_ref(&unique_id))
                    .expect("StartDeleteSnapshotsPreview big");
                let res_big = wait_for_preview_done(client, &p_big)
                    .result
                    .expect("big preview result");
                assert!(
                    res_big.estimated_freed_bytes.is_some_and(|b| b >= 100_000),
                    "expected >= 100 KiB estimated reclaim, got {:?}",
                    res_big.estimated_freed_bytes
                );

                // Preview all 3 snapshots: warns that all 3 snapshots of Home will be removed.
                let p_all = client
                    .start_delete_snapshots_preview(dest_id, &ids3)
                    .expect("StartDeleteSnapshotsPreview all");
                let st_all = wait_for_preview_done(client, &p_all);
                assert_eq!(st_all.state, "done", "preview all failed: {st_all:?}");
                let res_all = st_all.result.expect("preview all result");
                assert_eq!(res_all.removes_all_for_backups.len(), 1);
                assert_eq!(res_all.removes_all_for_backups[0].backup_name, "Home");
                assert_eq!(res_all.removes_all_for_backups[0].total_snapshots, 3);

                // While backup is held active: `busy == true`, and `--no-lock` preview still succeeds!
                r.wrapper.hold("backup");
                let b_run = client.start_backup(&fx.backup_id_str).unwrap();
                wait_for_state(client, TIMEOUT, "backup active & busy", |s| {
                    dest_summary(s, &fx.dest.id).busy
                });
                let p_during = client
                    .start_delete_snapshots_preview(dest_id, std::slice::from_ref(&ids2[0]))
                    .unwrap();
                assert_eq!(wait_for_preview_done(client, &p_during).state, "done");
                r.wrapper.release("backup");
                assert_eq!(
                    wait_for_run_finished(client, &b_run).status(),
                    RunStatus::Ok
                );

                // Deterministic cancel of preview while held in `forget`.
                let prior_forget = r.wrapper.of('S', "forget").len();
                r.wrapper.hold("forget");
                let p_cancel = client
                    .start_delete_snapshots_preview(dest_id, std::slice::from_ref(&ids2[0]))
                    .expect("StartDeleteSnapshotsPreview cancel");
                r.wrapper.wait_for('S', "forget", prior_forget + 1, TIMEOUT);
                client
                    .cancel_delete_snapshots_preview(&p_cancel)
                    .expect("CancelDeleteSnapshotsPreview");
                r.wrapper.release("forget");
                let st_cancel = wait_for_preview_done(client, &p_cancel);
                assert_eq!(st_cancel.state, "cancelled");
                r.daemon.stop();
            }
        },
    );
}

/// AC-M7-385-3: `DeleteSnapshots` requires a fresh, unconsumed, matching `preview_id` (`PreviewRequired`),
/// and does not consume a valid preview on `AlreadyRunning` / `RestoreRunning`.
#[test]
fn ac_m7_385_3_delete_requires_fresh_matching_preview() {
    let variant = latest_variant();
    run_isolated_test(
        "ac_m7_385_3_delete_requires_fresh_matching_preview",
        "KESTIC_M7_385_3_INNER",
        |tmp| {
            let _fakes = StdFakes::start();
            let r = rig(tmp, &variant, "ac3");
            let fx = r.add_backup("Home", |b| {
                b.retention = RetentionPolicy::empty();
                b.retention.keep_last = Some(KeepCount::Unlimited);
            });
            let other_dest = r.add_destination("Other", |_| {});
            let client = &r.daemon.client;
            let dest_id = fx.dest.id.as_str();

            let ids1 = run_backup_and_list_ids(
                client,
                &fx.backup_id_str,
                &fx.src_dir.join("a.bin"),
                b"AAA",
            );
            assert_eq!(ids1.len(), 1);
            let all = run_backup_and_list_ids(
                client,
                &fx.backup_id_str,
                &fx.src_dir.join("b.bin"),
                b"BBB",
            );
            assert_eq!(all.len(), 2);
            let id0 = all[0].clone();
            let id1 = all[1].clone();

            // Missing / unknown preview_id -> PreviewRequired.
            let err_empty = client
                .delete_snapshots(dest_id, std::slice::from_ref(&id0), "")
                .unwrap_err();
            assert_dbus_error_name(&err_empty, "net.daester.Kestic.Error.PreviewRequired");
            let err_unknown = client
                .delete_snapshots(dest_id, std::slice::from_ref(&id0), "nonexistent")
                .unwrap_err();
            assert_dbus_error_name(&err_unknown, "net.daester.Kestic.Error.PreviewRequired");

            // Preview for id0 on dest_id: wrong snapshot_ids or wrong destination_id -> PreviewRequired.
            let p = client
                .start_delete_snapshots_preview(dest_id, std::slice::from_ref(&id0))
                .unwrap();
            assert_eq!(wait_for_preview_done(client, &p).state, "done");

            let err_mismatch = client.delete_snapshots(dest_id, &[id1], &p).unwrap_err();
            assert_dbus_error_name(&err_mismatch, "net.daester.Kestic.Error.PreviewRequired");
            let err_other_dest = client
                .delete_snapshots(other_dest.id.as_str(), std::slice::from_ref(&id0), &p)
                .unwrap_err();
            assert_dbus_error_name(&err_other_dest, "net.daester.Kestic.Error.PreviewRequired");

            // Advance clock > 10 minutes -> PreviewRequired.
            r.clock.advance(Duration::from_mins(11));
            let err_expired = client
                .delete_snapshots(dest_id, std::slice::from_ref(&id0), &p)
                .unwrap_err();
            assert_dbus_error_name(&err_expired, "net.daester.Kestic.Error.PreviewRequired");

            // AC-M7-385-3 (b): AlreadyRunning does NOT consume a valid preview.
            let p2 = client
                .start_delete_snapshots_preview(dest_id, std::slice::from_ref(&id0))
                .unwrap();
            assert_eq!(wait_for_preview_done(client, &p2).state, "done");
            r.wrapper.hold("backup");
            let b_run = client.start_backup(&fx.backup_id_str).unwrap();
            wait_for_state(client, TIMEOUT, "backup running", |s| {
                dest_summary(s, &fx.dest.id).busy
            });
            let err_busy = client
                .delete_snapshots(dest_id, std::slice::from_ref(&id0), &p2)
                .unwrap_err();
            assert_dbus_error_name(&err_busy, "net.daester.Kestic.Error.AlreadyRunning");
            r.wrapper.release("backup");
            assert_eq!(
                wait_for_run_finished(client, &b_run).status(),
                RunStatus::Ok
            );

            // Same p2 still works now, and is consumed after 1 use.
            let run_id = client
                .delete_snapshots(dest_id, std::slice::from_ref(&id0), &p2)
                .expect("unconsumed preview succeeds once free");
            let run = wait_for_run_finished(client, &run_id);
            assert_eq!(run.status(), RunStatus::Ok, "delete run failed: {run:?}");
            let err_reuse = client.delete_snapshots(dest_id, &[id0], &p2).unwrap_err();
            assert_dbus_error_name(&err_reuse, "net.daester.Kestic.Error.PreviewRequired");
            r.daemon.stop();
        },
    );
}

/// AC-M7-385-4 (a, b, c): executes `forget <ids>` then `prune` on 0.18.0 + latest, records history
/// (`MaintenanceStats` incl. `freed_bytes`), updates `last_snapshot_missing` & `last_prune_at_unix`,
/// and aborts cleanly with `SnapshotMissing` if a snapshot vanished externally.
#[test]
fn ac_m7_385_4_deletes_ids_prunes_records_history_and_vanished_guard() {
    run_isolated_test(
        "ac_m7_385_4_deletes_ids_prunes_records_history_and_vanished_guard",
        "KESTIC_M7_385_4_INNER",
        |tmp| {
            for variant in restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M7-385-4"))
            {
                let sub_tmp = tmp.join(variant.label);
                fs::create_dir_all(&sub_tmp).unwrap();
                let _fakes = StdFakes::start();
                let r = rig(&sub_tmp, &variant, "ac4");
                let fx = r.add_backup("Home", |_| {});
                let client = &r.daemon.client;
                let dest_id = fx.dest.id.as_str();

                let ids1 = run_backup_and_list_ids(
                    client,
                    &fx.backup_id_str,
                    &fx.src_dir.join("a.bin"),
                    &vec![0x11u8; 32 * 1024],
                );
                assert_eq!(ids1.len(), 1);
                let ids = run_backup_and_list_ids(
                    client,
                    &fx.backup_id_str,
                    &fx.src_dir.join("b.bin"),
                    &vec![0x22u8; 32 * 1024],
                );
                assert_eq!(ids.len(), 2);
                let newest_id = ids[0].clone();
                let older_id = ids[1].clone();

                // Pause scheduled backups before deleting so no timed run lands between
                // `delete_snapshots` and `list_backup_snapshots`.
                client
                    .pause_backup(&fx.backup_id_str, &PauseDuration::Indefinite)
                    .unwrap();
                wait_for_state(client, TIMEOUT, "dest idle before delete", |s| {
                    !dest_summary(s, &fx.dest.id).busy
                });

                let p = client
                    .start_delete_snapshots_preview(dest_id, std::slice::from_ref(&newest_id))
                    .unwrap();
                assert_eq!(wait_for_preview_done(client, &p).state, "done");
                let run_id = client.delete_snapshots(dest_id, &[newest_id], &p).unwrap();
                let run = wait_for_run_finished(client, &run_id);
                assert_eq!(run.status(), RunStatus::Ok, "delete run failed: {run:?}");
                assert!(matches!(run.kind(), RunKind::Maintenance));
                assert_eq!(run.commands().len(), 2);
                assert!(run.commands()[0].args.iter().any(|a| a == "forget"));
                assert!(run.commands()[1].args.iter().any(|a| a == "prune"));
                let maint = run.maintenance().expect("MaintenanceStats recorded");
                assert!(maint.pruned);
                assert!(maint.freed_bytes.is_some());
                assert_eq!(maint.forgets.len(), 1);
                assert_eq!(maint.forgets[0].removed_snapshots, Some(1));

                let st = state(client);
                assert!(dest_summary(&st, &fx.dest.id).last_prune_at_unix.is_some());
                assert!(backup_summary(&st, &fx.backup.id).last_snapshot_missing);

                wait_for_state(client, TIMEOUT, "dest idle", |s| {
                    !dest_summary(s, &fx.dest.id).busy
                });

                let remaining = client
                    .list_backup_snapshots(&fx.backup_id_str)
                    .unwrap()
                    .current_snapshots;
                assert_eq!(remaining.len(), 1);
                assert_eq!(remaining[0].id, older_id);

                // External disappearance -> SnapshotMissing without calling forget or prune.
                let p_vanished = client
                    .start_delete_snapshots_preview(dest_id, std::slice::from_ref(&older_id))
                    .unwrap();
                assert_eq!(wait_for_preview_done(client, &p_vanished).state, "done");
                let out = Command::new(&variant.bin)
                    .args([
                        "forget",
                        "--retry-lock",
                        "15s",
                        "--unsafe-allow-remove-all",
                        &older_id,
                    ])
                    .env("RESTIC_REPOSITORY", &fx.repo_dir)
                    .env("RESTIC_PASSWORD", &fx.password)
                    .env("RESTIC_CACHE_DIR", sub_tmp.join("rcache"))
                    .output()
                    .unwrap();
                assert!(
                    out.status.success(),
                    "external forget failed: {}",
                    String::from_utf8_lossy(&out.stderr)
                );

                let r_vanished = client
                    .delete_snapshots(dest_id, &[older_id], &p_vanished)
                    .unwrap();
                let run_vanished = wait_for_run_finished(client, &r_vanished);
                assert_eq!(run_vanished.status(), RunStatus::Error);
                assert_eq!(run_vanished.error_kind(), Some(ErrorKind::SnapshotMissing));
                assert!(
                    run_vanished.commands().is_empty(),
                    "must not call forget or prune"
                );
                r.daemon.stop();
            }
        },
    );
}

/// AC-M7-385-4 (d): `CancelRun` during `forget` sends `SIGTERM` to restic, ends `Cancelled`, and skips `prune`.
#[test]
fn ac_m7_385_4_cancel_run_skips_prune() {
    run_isolated_test(
        "ac_m7_385_4_cancel_run_skips_prune",
        "KESTIC_M7_385_4_CANCEL_INNER",
        |tmp| {
            for variant in restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M7-385-4"))
            {
                let sub_tmp = tmp.join(variant.label);
                fs::create_dir_all(&sub_tmp).unwrap();
                let _fakes = StdFakes::start();
                let r = rig(&sub_tmp, &variant, "ac4_cancel");
                let fx = r.add_backup("Home", |_| {});
                let client = &r.daemon.client;
                let dest_id = fx.dest.id.as_str();

                let ids = run_backup_and_list_ids(
                    client,
                    &fx.backup_id_str,
                    &fx.src_dir.join("a.bin"),
                    b"AAA",
                );
                let p = client
                    .start_delete_snapshots_preview(dest_id, &ids)
                    .unwrap();
                assert_eq!(wait_for_preview_done(client, &p).state, "done");

                let prior_forget = r.wrapper.of('S', "forget").len();
                r.wrapper.hold("forget");
                let run_id = client.delete_snapshots(dest_id, &ids, &p).unwrap();
                r.wrapper.wait_for('S', "forget", prior_forget + 1, TIMEOUT);
                client.cancel_run(&run_id).expect("CancelRun");
                r.wrapper.release("forget");

                let run = wait_for_run_finished(client, &run_id);
                assert_eq!(run.status(), RunStatus::Cancelled);
                assert_eq!(
                    run.commands().len(),
                    1,
                    "prune must not run after cancelled forget"
                );
                assert!(run.commands()[0].args.iter().any(|a| a == "forget"));
                r.daemon.stop();
            }
        },
    );
}

/// AC-M7-385-5 (a): `DestinationClaims` refuses concurrent `DeleteSnapshots` during restore (`RestoreRunning`),
/// and queues `StartRestore` while `DeleteSnapshots` runs.
#[test]
fn ac_m7_385_5_a_destination_claims_and_queueing() {
    let variant = latest_variant();
    run_isolated_test(
        "ac_m7_385_5_a_destination_claims_and_queueing",
        "KESTIC_M7_385_5_A_INNER",
        |tmp| {
            let _fakes = StdFakes::start();
            let r = rig(tmp, &variant, "ac5a");
            let fx = r.add_backup("Home", |_| {});
            let client = &r.daemon.client;
            let dest_id = fx.dest.id.as_str();

            let ids1 = run_backup_and_list_ids(
                client,
                &fx.backup_id_str,
                &fx.src_dir.join("a.bin"),
                b"AAA",
            );
            assert_eq!(ids1.len(), 1);
            let ids = run_backup_and_list_ids(
                client,
                &fx.backup_id_str,
                &fx.src_dir.join("b.bin"),
                b"BBB",
            );

            // Preview for ids[1] (older).
            let p = client
                .start_delete_snapshots_preview(dest_id, std::slice::from_ref(&ids[1]))
                .unwrap();
            assert_eq!(wait_for_preview_done(client, &p).state, "done");

            // Hold restore on dest -> DeleteSnapshots rejected with RestoreRunning.
            let prior_restore = r.wrapper.of('S', "restore").len();
            r.wrapper.hold("restore");
            let restore_req = RestoreRequest {
                destination_id: dest_id.to_string(),
                snapshot_id: ids[0].clone(),
                selection: Vec::new(),
                target: RestoreTarget::NewFolder {
                    dir: tmp.join("restore_out1").to_string_lossy().into_owned(),
                },
                overwrite: RestoreOverwrite::Never,
                preview_id: None,
            };
            let rest_run = client.start_restore(&restore_req).unwrap();
            r.wrapper
                .wait_for('S', "restore", prior_restore + 1, TIMEOUT);
            let err_rest = client
                .delete_snapshots(dest_id, std::slice::from_ref(&ids[1]), &p)
                .unwrap_err();
            assert_dbus_error_name(&err_rest, "net.daester.Kestic.Error.RestoreRunning");
            r.wrapper.release("restore");
            assert_eq!(
                wait_for_run_finished(client, &rest_run).status(),
                RunStatus::Ok
            );

            // Hold DeleteSnapshots -> StartRestore queues and completes after DeleteSnapshots finishes.
            let prior_forget = r.wrapper.of('S', "forget").len();
            r.wrapper.hold("forget");
            let del_run = client
                .delete_snapshots(dest_id, std::slice::from_ref(&ids[1]), &p)
                .unwrap();
            r.wrapper.wait_for('S', "forget", prior_forget + 1, TIMEOUT);

            let restore_req2 = RestoreRequest {
                destination_id: dest_id.to_string(),
                snapshot_id: ids[0].clone(),
                selection: Vec::new(),
                target: RestoreTarget::NewFolder {
                    dir: tmp.join("restore_out2").to_string_lossy().into_owned(),
                },
                overwrite: RestoreOverwrite::Never,
                preview_id: None,
            };
            let rest_queued = client.start_restore(&restore_req2).unwrap();
            r.wrapper.release("forget");

            assert_eq!(
                wait_for_run_finished(client, &del_run).status(),
                RunStatus::Ok
            );
            assert_eq!(
                wait_for_run_finished(client, &rest_queued).status(),
                RunStatus::Ok
            );
            r.daemon.stop();
        },
    );
}

/// Regression for Must-Fix 1: `StartRestore` during exclusive maintenance preflight (`cat config`
/// held) must wake up cleanly when maintenance yields `RestoreRunning`, without stranding `Pending`
/// or blocking subsequent maintenance/delete runs.
#[test]
fn ac_m7_385_5_a_restore_during_maintenance_preflight_does_not_strand() {
    let variant = latest_variant();
    run_isolated_test(
        "ac_m7_385_5_a_restore_during_maintenance_preflight_does_not_strand",
        "KESTIC_M7_385_5A_MAINT_INNER",
        |tmp| {
            let _fakes = StdFakes::start();
            let r = rig(tmp, &variant, "ac5am");
            let fx = r.add_backup("Home", |_| {});
            let client = &r.daemon.client;
            let dest_id = fx.dest.id.as_str();

            let ids = run_backup_and_list_ids(
                client,
                &fx.backup_id_str,
                &fx.src_dir.join("a.bin"),
                b"AAA",
            );

            let prior_ver = r.wrapper.of('S', "version").len();
            r.wrapper.hold("version");
            std::thread::scope(|s| {
                let maint_handle = s.spawn(|| client.run_destination_maintenance(dest_id));
                r.wrapper.wait_for('S', "version", prior_ver + 1, TIMEOUT);

                let restore_req = RestoreRequest {
                    destination_id: dest_id.to_string(),
                    snapshot_id: ids[0].clone(),
                    selection: Vec::new(),
                    target: RestoreTarget::NewFolder {
                        dir: tmp.join("restore_maint").to_string_lossy().into_owned(),
                    },
                    overwrite: RestoreOverwrite::Never,
                    preview_id: None,
                };
                let rest_handle = s.spawn(move || client.start_restore(&restore_req));
                r.wrapper.wait_for('S', "version", prior_ver + 2, TIMEOUT);
                r.wrapper.release("version");

                let maint_res = maint_handle.join().expect("maint thread");
                let rest_run = rest_handle.join().expect("restore thread").unwrap();
                match maint_res {
                    Ok(maint_id) => {
                        assert_eq!(
                            wait_for_run_finished(client, &maint_id).status(),
                            RunStatus::Ok
                        );
                    }
                    Err(err) => {
                        assert_dbus_error_name(&err, "net.daester.Kestic.Error.RestoreRunning");
                    }
                }
                assert_eq!(
                    wait_for_run_finished(client, &rest_run).status(),
                    RunStatus::Ok
                );
            });

            let follow_up_maint = client
                .run_destination_maintenance(dest_id)
                .expect("destination must not remain blocked after restore completes");
            assert_eq!(
                wait_for_run_finished(client, &follow_up_maint).status(),
                RunStatus::Ok
            );
            r.daemon.stop();
        },
    );
}

/// AC-M7-385-5 (b): `rest-server --append-only` refuses `forget` on both `0.18.0` (exit 0 + 403)
/// and `latest` (exit 3), mapping cleanly to `ErrorKind::AppendOnly` without running `prune`.
#[test]
fn ac_m7_385_5_append_only_refusal_018_and_latest() {
    run_isolated_test(
        "ac_m7_385_5_append_only_refusal_018_and_latest",
        "KESTIC_M7_385_5_INNER",
        |tmp| {
            for variant in restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M7-385-5"))
            {
                let sub_tmp = tmp.join(variant.label);
                let port = free_loopback_port();
                let data = sub_tmp.join("rest-data");
                fs::create_dir_all(&data).unwrap();
                let addr = format!("127.0.0.1:{port}");
                let mut cmd = Command::new(rest_server_binary());
                cmd.args([
                    "--path",
                    &data.to_string_lossy(),
                    "--listen",
                    &addr,
                    "--no-auth",
                    "--append-only",
                ]);
                let mut server = KillOnDrop::spawn(
                    cmd.stdout(Stdio::null()).stderr(Stdio::null()),
                    "rest-server",
                );
                let _stream = wait_listening(
                    Some(&mut server),
                    port,
                    Duration::from_secs(5),
                    "rest-server",
                    String::new,
                );

                let _fakes = StdFakes::start();
                let r = rig(&sub_tmp, &variant, "ac5_ao");
                let client = &r.daemon.client;

                let dest = Destination::new(
                    "AppendOnly",
                    DestinationKind::Rest {
                        url: format!("http://{addr}"),
                        username: None,
                    },
                )
                .unwrap();
                let pw = strong_password();
                let dest_id = client
                    .add_destination(&dest, "init", &pw, &BackendSecrets::default())
                    .unwrap();

                let src = sub_tmp.join("src");
                fs::create_dir_all(&src).unwrap();
                let mut b = kestic_core::model::Backup::new(
                    "AO Backup",
                    Source::folder(src.clone()),
                    kestic_core::model::DestinationId::parse(&dest_id).unwrap(),
                )
                .unwrap();
                b.excludes.exclude_caches = false;
                let backup_id = client.add_backup(&b).unwrap();

                let ids = run_backup_and_list_ids(client, &backup_id, &src.join("a.txt"), b"hello");
                assert_eq!(ids.len(), 1);

                let p = client
                    .start_delete_snapshots_preview(&dest_id, &ids)
                    .unwrap();
                assert_eq!(wait_for_preview_done(client, &p).state, "done");

                let run_id = client.delete_snapshots(&dest_id, &ids, &p).unwrap();
                let run = wait_for_run_finished(client, &run_id);
                assert_eq!(
                    run.status(),
                    RunStatus::Warning,
                    "expected Warning: {run:?}"
                );
                assert_eq!(run.error_kind(), Some(ErrorKind::AppendOnly));
                assert_eq!(
                    run.commands().len(),
                    1,
                    "prune must NOT run after AppendOnly"
                );

                let snaps_after = client
                    .list_backup_snapshots(&backup_id)
                    .unwrap()
                    .current_snapshots;
                assert_eq!(snaps_after.len(), 1);
                r.daemon.stop();
            }
        },
    );
}

fn wait_for_foreign_preview_done(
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
        is_removable: false,
        fs_uuid: None,
        drive_label: None,
        mount_relative_path: None,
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
            let rig = DaemonRig::start(root, &latest_variant(), "docs", START, |_| {});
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
            let preview_st = wait_for_foreign_preview_done(client, &preview_id);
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
            rig.daemon.stop();
        },
    );
}
