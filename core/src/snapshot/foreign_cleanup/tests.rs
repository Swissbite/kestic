// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::backup::source::SourceKind;
use crate::model::{
    Backup, BackupId, DestinationId, ExcludeRules, RetentionPolicy, RunConditions, Schedule, Source,
};
use crate::snapshot::SnapshotId;
use std::path::PathBuf;

fn make_backup(id: &str, adopted_from: Option<&str>) -> Backup {
    Backup {
        id: BackupId::parse(id).expect("backup id"),
        name: format!("Backup {id}"),
        source: Source {
            path: PathBuf::from("/home/user/docs"),
            kind: SourceKind::Folder,
            identity: None,
            drive_label: None,
        },
        destination_id: DestinationId::parse("destaaaa").expect("dest id"),
        excludes: ExcludeRules::default(),
        schedule: Schedule::ManualOnly,
        run_conditions: RunConditions::default(),
        retention: RetentionPolicy::standard(),
        overdue_threshold: None,
        unplugged_reminder_days: None,
        adopted_from: adopted_from.map(|s| BackupId::parse(s).expect("adopted_from")),
    }
}

fn snap(id_char: char, hostname: &str, tags: &[&str]) -> ResticSnapshot {
    let full = std::iter::repeat_n(id_char, 64).collect::<String>();
    ResticSnapshot {
        id: SnapshotId::parse(full).expect("snapshot id"),
        short_id: Some(std::iter::repeat_n(id_char, 8).collect()),
        time: "2026-12-01T12:00:00Z".to_string(),
        hostname: Some(hostname.to_string()),
        username: Some("user".to_string()),
        uid: Some(1000),
        paths: vec!["/home/user/docs".to_string()],
        tags: tags.iter().map(|s| (*s).to_string()).collect(),
        program_version: None,
        summary: None,
        original: None,
    }
}

#[test]
fn ac_m8_547_4_foreign_cleanup_planner_and_orphaned_meta() {
    let backups = vec![
        make_backup("newaaaaa", Some("oldaaaaa")),
        make_backup("newbbbbb", Some("oldbbbbb")),
    ];
    let snapshots = vec![
        snap('1', "laptop", &["kestic:newaaaaa"]),
        snap('2', "laptop", &["kestic-meta:oldaaaaa"]),
        snap('3', "laptop", &["kestic:oldbbbbb"]),
        snap('4', "laptop", &["kestic-meta:oldbbbbb"]),
        snap('5', "workstation", &["kestic:forccccc"]),
        snap('6', "nas", &["kestic:forccccc"]),
        snap('7', "workstation", &["kestic-meta:forccccc"]),
        snap('8', "other", &[]),
    ];

    let inv = plan_foreign_cleanup_inventory(&snapshots, &backups);

    // (a) Foreign kestic:<id> groups include hostnames, snapshot_count, snapshot_ids, and
    // associated kestic-meta:<id> IDs (`oldbbbbb` and `forccccc`).
    assert_eq!(inv.foreign_backups.len(), 2);
    let for3 = inv
        .foreign_backups
        .iter()
        .find(|g| g.backup_id == "forccccc")
        .expect("forccccc present");
    assert_eq!(for3.hostnames, vec!["nas", "workstation"]);
    assert_eq!(for3.snapshot_count, 2);
    assert_eq!(for3.snapshot_ids.len(), 2);
    assert_eq!(for3.meta_snapshot_ids, vec!["7".repeat(64)]);
    assert!(for3.is_described);

    // (b) Only `oldaaaaa` has zero kestic:<old> snapshots left after completed adoption;
    // `oldbbbbb` must NOT be marked orphaned during incomplete adoption.
    assert_eq!(inv.orphaned_meta.len(), 1);
    assert_eq!(inv.orphaned_meta[0].old_backup_id, "oldaaaaa");
    assert_eq!(inv.orphaned_meta[0].adopted_by_backup_id, "newaaaaa");
    assert_eq!(inv.orphaned_meta[0].snapshot_ids, vec!["2".repeat(64)]);

    // (c) > 1000 snapshots for a foreign backup are all selected and chunked at MAX_DELETE_SNAPSHOT_IDS.
    let many_snaps: Vec<ResticSnapshot> = (0..1005)
        .map(|i| {
            let full = format!("{i:064x}");
            ResticSnapshot {
                id: SnapshotId::parse(full).expect("hex id"),
                short_id: Some(format!("{i:08x}")),
                time: "2026-12-01T12:00:00Z".to_string(),
                hostname: Some("workstation".to_string()),
                username: Some("user".to_string()),
                uid: Some(1000),
                paths: vec!["/home/user/docs".to_string()],
                tags: vec!["kestic:forccccc".to_string()],
                program_version: None,
                summary: None,
                original: None,
            }
        })
        .collect();
    let (_, _, all_ids) =
        validate_and_select_foreign_cleanup(&many_snaps, &backups, &["forccccc".to_string()], &[])
            .expect("select 1005");
    assert_eq!(all_ids.len(), 1005);
    let chunks: Vec<&[String]> = all_ids.chunks(MAX_DELETE_SNAPSHOT_IDS).collect();
    assert_eq!(chunks.len(), 2);
    assert_eq!(chunks[0].len(), 1000);
    assert_eq!(chunks[1].len(), 5);
}

#[cfg(unix)]
#[test]
fn ac_m8_547_5_b_foreign_cleanup_forget_chunks_over_1000_ids() {
    use crate::clock::FakeClock;
    use crate::model::{
        DestinationKind, DestinationSecretRefs, MaintenanceSchedule, UntaggedRetentionConfig,
    };
    use crate::provider::ResolvedRestic;
    use crate::secrets::{InMemorySecretStore, SecretKind, SecretStore, SecretValue};
    use semver::Version;
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().expect("tempdir");
    let fake_restic = dir.path().join("restic");
    std::fs::write(&fake_restic, "#!/bin/sh\nexit 0\n").expect("write script");
    std::fs::set_permissions(&fake_restic, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let repo = dir.path().join("repo");
    std::fs::create_dir_all(&repo).expect("mkdir repo");

    let dest_id = DestinationId::parse("destaaaa").expect("id");
    let kind = DestinationKind::Local { path: repo };
    let dest = Destination {
        id: dest_id.clone(),
        name: "Local".to_string(),
        kind: kind.clone(),
        secrets: DestinationSecretRefs::for_destination(&dest_id, &kind),
        recovery_kit: None,
        daily_key_pending_removal: None,
        read_only: false,
        password_via_env: false,
        maintenance: MaintenanceSchedule::default(),
        untagged_retention: UntaggedRetentionConfig::default(),
        is_removable: false,
        fs_uuid: None,
        drive_label: None,
        mount_relative_path: None,
    };
    let resolved = ResolvedRestic {
        binary: fake_restic,
        version: Version::new(0, 20, 0),
    };
    let kestic_bin = PathBuf::from("/bin/true");
    let secret_store = InMemorySecretStore::new();
    secret_store
        .set_secret(
            &dest.id,
            &SecretKind::Repo,
            &SecretValue::from_str_secret("pw"),
        )
        .expect("set secret");
    let clock = FakeClock::new(time::macros::datetime!(2026-12-01 12:00 UTC));
    let runtime = ResticRuntime {
        resolved: &resolved,
        kestic_binary: &kestic_bin,
        secret_store: &secret_store,
        clock: &clock,
        cache_dir: None,
        runtime_dir: None,
        ssh_config: None,
    };

    let ids: Vec<String> = (0..1005).map(|i| format!("{i:064x}")).collect();
    let out = execute_foreign_cleanup_forget_chunked_runs(&dest, &ids, &runtime, None, &[]);
    assert!(!out.cancelled);
    assert!(out.error.is_none());
    assert_eq!(out.results.len(), 2);
    assert_eq!(
        out.results[0]
            .command_record
            .args
            .iter()
            .filter(|a| a.len() == 64)
            .count(),
        1000
    );
    assert_eq!(
        out.results[1]
            .command_record
            .args
            .iter()
            .filter(|a| a.len() == 64)
            .count(),
        5
    );
}
