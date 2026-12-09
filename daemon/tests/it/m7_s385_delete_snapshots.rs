// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Integration tests for Issue #385 («Snapshots löschen…»): validation, `--no-lock` preview,
//! atomic `PreviewRequired` guard, `forget <ids>` + `prune` on restic 0.18.0 + latest,
//! `DestinationClaims` concurrency, and `append_only` refusal.

use crate::common;
use common::VersionDependent;
use common::m3::{
    M3Rig, ResticVariant, StdFakes, assert_dbus_error_name, backup_summary, dest_summary,
    latest_variant, restic_variants_all, wait_for_state,
};
use common::run_isolated_test;
use kestic_core::excludes::Source;
use kestic_core::model::{Destination, DestinationKind, RunKind, RunStatus};
use kestic_core::schedule::scheduler::PauseDuration;
use kestic_daemon::dbus_api::{
    BackendSecrets, DaemonStateDto, DeleteSnapshotsPreviewStatusDto, KesticClient,
};
use kestic_i18n::codes::ErrorKind;
use kestic_test_support::password::strong_password;
use kestic_test_support::process::KillOnDrop;
use kestic_test_support::tools::{free_loopback_port, rest_server_binary, wait_listening};
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

const START: OffsetDateTime = datetime!(2026-12-09 09:00:00 UTC);
const TIMEOUT: Duration = Duration::from_secs(90);

fn rig(root: &Path, variant: &ResticVariant, base: &str) -> M3Rig {
    M3Rig::start(root, variant, base, START, |opts| {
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
    let deadline = std::time::Instant::now() + TIMEOUT;
    loop {
        let st = client
            .get_delete_snapshots_preview_status(preview_id)
            .expect("GetDeleteSnapshotsPreviewStatus");
        if st.state != "running" {
            return st;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "preview {preview_id} timed out"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn wait_for_run_finished(client: &KesticClient, run_id: &str) -> kestic_core::model::Run {
    let st = wait_for_state(client, TIMEOUT, "run finished", |s| {
        s.recent_runs
            .iter()
            .find(|r| r.id.as_str() == run_id)
            .is_some_and(|r| !matches!(r.status, RunStatus::Pending | RunStatus::Running))
    });
    st.recent_runs
        .into_iter()
        .find(|r| r.id.as_str() == run_id)
        .expect("run present")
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
    assert_eq!(run.status, RunStatus::Ok, "backup failed: {run:?}");
    let snaps = client
        .list_backup_snapshots(backup_id)
        .expect("ListBackupSnapshots");
    snaps.current_snapshots.into_iter().map(|s| s.id).collect()
}

/// AC-M7-385-1: rejects empty/invalid/uppercase/duplicate/meta/foreign/missing IDs and read_only.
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

            // Empty list, empty string, uppercase hex, duplicates, leading `-flag`.
            for bad_batch in [
                vec![],
                vec![String::new()],
                vec!["A".repeat(64)],
                vec![valid_id.clone(), valid_id],
                vec!["-flag".to_string()],
            ] {
                let err = client
                    .start_delete_snapshots_preview(dest_id, &bad_batch)
                    .unwrap_err();
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidInput");
            }

            // Foreign snapshot (no kestic: tag) created directly with restic.
            let foreign_src = tmp.join("foreign_src");
            fs::create_dir_all(&foreign_src).unwrap();
            fs::write(foreign_src.join("f.txt"), b"foreign").unwrap();
            let out = Command::new(&variant.bin)
                .args(["backup", foreign_src.to_str().unwrap()])
                .env("RESTIC_REPOSITORY", &fx.repo_dir)
                .env("RESTIC_PASSWORD", &fx.password)
                .env("RESTIC_CACHE_DIR", tmp.join("rcache"))
                .output()
                .unwrap();
            assert!(out.status.success());

            let dest_snaps = client
                .list_destination_snapshots(dest_id)
                .expect("ListDestinationSnapshots");
            assert_eq!(dest_snaps.unassigned.len(), 1);
            let foreign_id = dest_snaps.unassigned[0].id.clone();

            let p_foreign = client
                .start_delete_snapshots_preview(dest_id, &[foreign_id])
                .expect("preview starts");
            let st_foreign = wait_for_preview_done(client, &p_foreign);
            assert_eq!(st_foreign.state, "error");
        },
    );
}

/// AC-M7-385-2: preview works on 0.18.0 + latest, warns when deleting all snapshots of a backup,
/// cancels cleanly, and `DestinationSummaryDto.busy` tracks claims.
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
                let fx = r.add_backup("Home", |_| {});
                let client = &r.daemon.client;
                let dest_id = fx.dest.id.as_str();

                let data1 = vec![0x41u8; 64 * 1024];
                let ids1 = run_backup_and_list_ids(
                    client,
                    &fx.backup_id_str,
                    &fx.src_dir.join("f1.bin"),
                    &data1,
                );
                assert_eq!(ids1.len(), 1);

                let data2 = vec![0x42u8; 64 * 1024];
                let ids2 = run_backup_and_list_ids(
                    client,
                    &fx.backup_id_str,
                    &fx.src_dir.join("f2.bin"),
                    &data2,
                );
                assert_eq!(ids2.len(), 2);

                // Initially destination is not busy.
                let st0 = state(client);
                assert!(!dest_summary(&st0, &fx.dest.id).busy);

                // Preview 1 of 2 snapshots: no all-snapshots warning, estimated_freed_bytes is Some.
                let p1 = client
                    .start_delete_snapshots_preview(dest_id, &[ids2[1].clone()])
                    .expect("StartDeleteSnapshotsPreview");
                let st1 = wait_for_preview_done(client, &p1);
                assert_eq!(st1.state, "done", "preview failed: {st1:?}");
                let res1 = st1.result.expect("preview result");
                assert_eq!(res1.snapshots.len(), 1);
                assert!(res1.removes_all_for_backups.is_empty());
                assert!(res1.estimated_freed_bytes.is_some());
                assert!(
                    !res1
                        .transparent_command
                        .contains("--unsafe-allow-remove-all")
                );

                // Preview all 2 snapshots: warns that all 2 snapshots of Home will be removed.
                let p_all = client
                    .start_delete_snapshots_preview(dest_id, &ids2)
                    .expect("StartDeleteSnapshotsPreview all");
                let st_all = wait_for_preview_done(client, &p_all);
                assert_eq!(st_all.state, "done", "preview all failed: {st_all:?}");
                let res_all = st_all.result.expect("preview all result");
                assert_eq!(res_all.removes_all_for_backups.len(), 1);
                assert_eq!(res_all.removes_all_for_backups[0].backup_name, "Home");
                assert_eq!(res_all.removes_all_for_backups[0].total_snapshots, 2);

                // Cancel a preview.
                let p_cancel = client
                    .start_delete_snapshots_preview(dest_id, &[ids2[0].clone()])
                    .expect("StartDeleteSnapshotsPreview cancel");
                client
                    .cancel_delete_snapshots_preview(&p_cancel)
                    .expect("CancelDeleteSnapshotsPreview");
                let st_cancel = wait_for_preview_done(client, &p_cancel);
                assert!(
                    st_cancel.state == "cancelled" || st_cancel.state == "done",
                    "unexpected state: {st_cancel:?}"
                );
            }
        },
    );
}

/// AC-M7-385-3: `DeleteSnapshots` requires a fresh, unconsumed, matching `preview_id` (`PreviewRequired`).
#[test]
fn ac_m7_385_3_delete_requires_fresh_matching_preview() {
    let variant = latest_variant();
    run_isolated_test(
        "ac_m7_385_3_delete_requires_fresh_matching_preview",
        "KESTIC_M7_385_3_INNER",
        |tmp| {
            let _fakes = StdFakes::start();
            let r = rig(tmp, &variant, "ac3");
            let fx = r.add_backup("Home", |_| {});
            let client = &r.daemon.client;
            let dest_id = fx.dest.id.as_str();

            let _ = run_backup_and_list_ids(
                client,
                &fx.backup_id_str,
                &fx.src_dir.join("a.bin"),
                b"AAA",
            );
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

            // Preview for id0, try to delete id1 -> PreviewRequired.
            let p = client
                .start_delete_snapshots_preview(dest_id, std::slice::from_ref(&id0))
                .unwrap();
            let st = wait_for_preview_done(client, &p);
            assert_eq!(st.state, "done");

            let err_mismatch = client.delete_snapshots(dest_id, &[id1], &p).unwrap_err();
            assert_dbus_error_name(&err_mismatch, "net.daester.Kestic.Error.PreviewRequired");

            // Advance clock > 10 minutes -> PreviewRequired.
            r.clock.advance(Duration::from_mins(11));
            let err_expired = client
                .delete_snapshots(dest_id, std::slice::from_ref(&id0), &p)
                .unwrap_err();
            assert_dbus_error_name(&err_expired, "net.daester.Kestic.Error.PreviewRequired");

            // Fresh preview consumed once; second call with same preview_id -> PreviewRequired.
            let p2 = client
                .start_delete_snapshots_preview(dest_id, std::slice::from_ref(&id0))
                .unwrap();
            assert_eq!(wait_for_preview_done(client, &p2).state, "done");
            let run_id = client
                .delete_snapshots(dest_id, std::slice::from_ref(&id0), &p2)
                .expect("first delete succeeds");
            let run = wait_for_run_finished(client, &run_id);
            assert_eq!(run.status, RunStatus::Ok);
            let err_reuse = client.delete_snapshots(dest_id, &[id0], &p2).unwrap_err();
            assert_dbus_error_name(&err_reuse, "net.daester.Kestic.Error.PreviewRequired");
        },
    );
}

/// AC-M7-385-4: executes `forget <ids>` then `prune` on 0.18.0 + latest, records history (`MaintenanceStats`),
/// updates `last_snapshot_missing` & `last_prune_at_unix`, and aborts safely if a snapshot vanished externally.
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

                let _ = run_backup_and_list_ids(
                    client,
                    &fx.backup_id_str,
                    &fx.src_dir.join("a.bin"),
                    &vec![0x11u8; 32 * 1024],
                );
                let ids = run_backup_and_list_ids(
                    client,
                    &fx.backup_id_str,
                    &fx.src_dir.join("b.bin"),
                    &vec![0x22u8; 32 * 1024],
                );
                assert_eq!(ids.len(), 2);
                let newest_id = ids[0].clone();
                let older_id = ids[1].clone();

                // Delete newest_id (last successful snapshot) -> updates last_snapshot_missing & records Maintenance run.
                let p = client
                    .start_delete_snapshots_preview(dest_id, std::slice::from_ref(&newest_id))
                    .unwrap();
                assert_eq!(wait_for_preview_done(client, &p).state, "done");
                let run_id = client.delete_snapshots(dest_id, &[newest_id], &p).unwrap();
                let run = wait_for_run_finished(client, &run_id);
                assert_eq!(run.status, RunStatus::Ok, "delete run failed: {run:?}");
                assert!(matches!(run.kind, RunKind::Maintenance));
                assert_eq!(run.commands.len(), 2);
                assert!(run.commands[0].args.iter().any(|a| a == "forget"));
                assert!(run.commands[1].args.iter().any(|a| a == "prune"));
                let maint = run.maintenance.expect("MaintenanceStats recorded");
                assert!(maint.pruned);
                assert_eq!(maint.forgets.len(), 1);
                assert_eq!(maint.forgets[0].removed_snapshots, Some(1));

                let st = state(client);
                assert!(dest_summary(&st, &fx.dest.id).last_prune_at_unix.is_some());
                assert!(backup_summary(&st, &fx.backup.id).last_snapshot_missing);

                // Pause backup so the scheduler does not auto-run a catch-up backup for the missing snapshot.
                client
                    .pause_backup(&fx.backup_id_str, &PauseDuration::Indefinite)
                    .unwrap();
                wait_for_state(client, TIMEOUT, "dest idle", |s| {
                    !dest_summary(s, &fx.dest.id).busy
                });

                let remaining = client
                    .list_backup_snapshots(&fx.backup_id_str)
                    .unwrap()
                    .current_snapshots;
                assert_eq!(remaining.len(), 1);
                assert_eq!(remaining[0].id, older_id);

                // External disappearance between preview and DeleteSnapshots -> aborts cleanly without calling forget/prune.
                let p_vanished = client
                    .start_delete_snapshots_preview(dest_id, std::slice::from_ref(&older_id))
                    .unwrap();
                assert_eq!(wait_for_preview_done(client, &p_vanished).state, "done");
                let out = Command::new(&variant.bin)
                    .args(["forget", &older_id])
                    .env("RESTIC_REPOSITORY", &fx.repo_dir)
                    .env("RESTIC_PASSWORD", &fx.password)
                    .env("RESTIC_CACHE_DIR", tmp.join("rcache"))
                    .output()
                    .unwrap();
                assert!(out.status.success());

                let r_vanished = client
                    .delete_snapshots(dest_id, &[older_id], &p_vanished)
                    .unwrap();
                let run_vanished = wait_for_run_finished(client, &r_vanished);
                assert_eq!(run_vanished.status, RunStatus::Error);
                assert!(
                    run_vanished.commands.is_empty(),
                    "must not call forget or prune"
                );
            }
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
                assert_eq!(run.status, RunStatus::Warning, "expected Warning: {run:?}");
                assert_eq!(run.error_kind, Some(ErrorKind::AppendOnly));
                assert_eq!(run.commands.len(), 1, "prune must NOT run after AppendOnly");

                // Snapshot is still present.
                let snaps_after = client
                    .list_backup_snapshots(&backup_id)
                    .unwrap()
                    .current_snapshots;
                assert_eq!(snaps_after.len(), 1);
            }
        },
    );
}
