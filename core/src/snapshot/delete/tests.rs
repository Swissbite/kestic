// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests for targeted snapshot deletion (`AC-M7-385-1`, `AC-M7-385-2`, `AC-M7-385-5`).

use super::*;
use crate::model::{DestinationKind, RunStatus, SnapshotId, Source};
use crate::restic::ResticFailureKind;
use crate::restic::classify_exit;
use semver::Version;
use std::path::PathBuf;

fn hex_id(fill: char) -> String {
    std::iter::repeat_n(fill, 64).collect()
}

fn sample_backup(name: &str, dest_id: &crate::model::DestinationId) -> Backup {
    Backup::new(
        name,
        Source::folder(PathBuf::from("/tmp/src")),
        dest_id.clone(),
    )
    .unwrap()
}

fn sample_dest() -> Destination {
    Destination::new(
        "Local",
        DestinationKind::Local {
            path: PathBuf::from("/tmp/repo"),
        },
    )
    .unwrap()
}

fn sample_snap(id: &str, tags: &[&str]) -> ResticSnapshot {
    ResticSnapshot {
        id: SnapshotId::parse(id).expect("snapshot id"),
        short_id: Some(id[..8].to_string()),
        time: "2026-12-01T10:00:00Z".to_string(),
        hostname: Some("host".to_string()),
        paths: vec!["/tmp/src".to_string()],
        tags: tags.iter().map(|s| (*s).to_string()).collect(),
        username: None,
        uid: None,
        original: None,
        program_version: None,
        summary: None,
    }
}

/// AC-M7-385-1 (a): empty list, empty string, uppercase hex, duplicates, leading `-`, >1000 IDs.
#[test]
fn ac_m7_385_1_rejects_invalid_snapshot_id_inputs() {
    assert!(validate_delete_snapshot_ids(&[]).is_err());
    assert!(validate_delete_snapshot_ids(&[String::new()]).is_err());
    assert!(validate_delete_snapshot_ids(&["-flag".to_string()]).is_err());
    assert!(validate_delete_snapshot_ids(&["A".repeat(64)]).is_err());
    let valid = hex_id('a');
    assert!(validate_delete_snapshot_ids(&[valid.clone(), valid]).is_err());
    let too_many: Vec<String> = (0..=MAX_DELETE_SNAPSHOT_IDS)
        .map(|i| format!("{i:064x}"))
        .collect();
    assert!(validate_delete_snapshot_ids(&too_many).is_err());

    let ok = validate_delete_snapshot_ids(&[hex_id('b'), hex_id('a')]).unwrap();
    assert_eq!(ok, vec![hex_id('a'), hex_id('b')]);
}

/// AC-M7-385-1 (b) & AC-M7-385-2 (b): rejects meta/foreign/orphaned/missing/multi-tag snapshots,
/// ignores `kestic-meta:*` when computing `removes_all_for_backups`.
#[test]
fn ac_m7_385_1_and_2_plan_filters_scope_and_warns_last_snapshot() {
    let dest = sample_dest();
    let b1 = sample_backup("Home", &dest.id);
    let b1_tag = b1.tag();
    let b1_meta_tag = format!("kestic-meta:{}", b1.id);
    let s1 = hex_id('1');
    let s2 = hex_id('2');
    let s_meta = hex_id('3');
    let s_foreign = hex_id('4');
    let s_orphan = hex_id('5');
    let s_double = hex_id('6');

    let snaps = vec![
        sample_snap(&s1, &[&b1_tag]),
        sample_snap(&s2, &[&b1_tag]),
        sample_snap(&s_meta, &[&b1_meta_tag]),
        sample_snap(&s_foreign, &[]),
        sample_snap(&s_orphan, &["kestic:otherbackup"]),
        sample_snap(&s_double, &[&b1_tag, "kestic:otherbackup"]),
    ];

    // Rejects meta, foreign, orphaned, double-tagged, and missing IDs.
    for bad in [&s_meta, &s_foreign, &s_orphan, &s_double, &hex_id('9')] {
        assert!(
            plan_delete_snapshots(std::slice::from_ref(bad), &snaps, std::slice::from_ref(&b1))
                .is_err(),
            "expected rejection for {bad}"
        );
    }

    // Deleting 1 of 2 snapshots: no all-snapshots warning.
    let (targets, warnings) =
        plan_delete_snapshots(std::slice::from_ref(&s1), &snaps, std::slice::from_ref(&b1))
            .unwrap();
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].backup_id, b1.id);
    assert!(warnings.is_empty());

    // Deleting both snapshots of b1 (even with kestic-meta:b1 present): warns that all 2 are deleted.
    let (targets_all, warnings_all) =
        plan_delete_snapshots(&[s1, s2], &snaps, std::slice::from_ref(&b1)).unwrap();
    assert_eq!(targets_all.len(), 2);
    assert_eq!(warnings_all.len(), 1);
    assert_eq!(warnings_all[0].backup_id, b1.id);
    assert_eq!(warnings_all[0].total_snapshots, 2);
}

/// AC-M7-385-2 (a): dry-run command never uses `--unsafe-allow-remove-all`, uses `--no-lock`,
/// and sets `--json` only for >= 0.20.0.
#[test]
fn ac_m7_385_2_dry_run_command_spec_versions_and_flags() {
    let dest = sample_dest();
    let ids = vec![hex_id('a')];
    let r_018 = ResolvedRestic {
        binary: PathBuf::from("/usr/bin/restic"),
        version: Version::new(0, 18, 0),
    };
    let r_020 = ResolvedRestic {
        binary: PathBuf::from("/usr/bin/restic"),
        version: Version::new(0, 20, 0),
    };
    let spec_018 =
        build_forget_prune_dry_run_command_spec(&dest, &ids, &r_018, Path::new("/usr/bin/kestic"))
            .unwrap();
    assert!(!spec_018.json_output);
    assert!(spec_018.subcommand_args.contains(&"--prune".to_string()));
    assert!(spec_018.subcommand_args.contains(&"--dry-run".to_string()));
    assert!(spec_018.subcommand_args.contains(&"--no-lock".to_string()));
    assert!(
        !spec_018
            .subcommand_args
            .contains(&"--unsafe-allow-remove-all".to_string())
    );

    let spec_020 =
        build_forget_prune_dry_run_command_spec(&dest, &ids, &r_020, Path::new("/usr/bin/kestic"))
            .unwrap();
    assert!(spec_020.json_output);
}

/// AC-M7-385-5 (b): restic 0.18.0 `forget` against `--append-only` exits 0 with 403 stderr;
/// `classify_exit` must classify it as `AppendOnly` rather than `Ok`.
#[test]
fn ac_m7_385_5_classify_exit_0_append_only_refusal() {
    let stderr = "Remove(<snapshot/12345678>) failed: unexpected HTTP response (403): 403 Forbidden\nunable to remove snapshot/12345678 from the repository\n";
    let pres = classify_exit(0, None, Vec::new(), stderr);
    assert_eq!(pres.status, RunStatus::Warning);
    assert_eq!(pres.kind, ResticFailureKind::AppendOnly);
}

#[test]
fn is_snapshot_missing_error_matches_only_missing_snapshot_errors() {
    let dest = sample_dest();
    let b1 = sample_backup("A", &dest.id);
    let err = plan_delete_snapshots(&[hex_id('a')], &[], std::slice::from_ref(&b1))
        .expect_err("missing snapshot should error");
    assert!(is_snapshot_missing_error(&err));
    assert!(!is_snapshot_missing_error(&BackupRunError::InvalidModel(
        ModelError::InvalidBackup("snapshot_ids must not be empty".to_string())
    )));
    assert!(!is_snapshot_missing_error(&BackupRunError::InvalidModel(
        ModelError::InvalidDestination("other".to_string())
    )));
}
