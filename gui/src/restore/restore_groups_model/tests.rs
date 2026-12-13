// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests of the rows of «Other snapshots».

use super::*;
use kestic_core::snapshot::ResticSnapshot;
use kestic_daemon::dbus_api::{OrphanedBackupDto, SnapshotSummaryDto};

fn snapshot() -> SnapshotSummaryDto {
    let snaps: Vec<ResticSnapshot> = serde_json::from_str(include_str!(
        "../../../../core/tests/fixtures/snapshot_pre_0_17_no_summary.json"
    ))
    .expect("fixture JSON parses");
    SnapshotSummaryDto::from(snaps.into_iter().next().expect("one snapshot"))
}

fn backup(id: &str, count: u64, host: Option<&str>) -> OrphanedBackupDto {
    OrphanedBackupDto {
        backup_id: id.to_string(),
        count,
        latest_time: Some("2026-11-28T09:00:00Z".to_string()),
        latest_hostname: host.map(str::to_string),
        snapshots: vec![snapshot()],
    }
}

/// A listing of destination `id` with `unassigned` snapshots without a unique tag, orphaned
/// backup `o1` when `orphaned`, and the backups `described` of other computers.
fn listing(
    id: &str,
    unassigned: usize,
    orphaned: bool,
    described: Vec<OrphanedBackupDto>,
) -> Result<DestinationSnapshotsDto, String> {
    Ok(DestinationSnapshotsDto {
        destination_id: id.to_string(),
        error_kind: None,
        error_detail: None,
        backups: Vec::new(),
        unassigned: vec![snapshot(); unassigned],
        orphaned: if orphaned {
            vec![backup("o1", 1, Some("alt"))]
        } else {
            Vec::new()
        },
        described,
    })
}

fn answered(listed: &Result<DestinationSnapshotsDto, String>) -> LoadedDestination<'_> {
    LoadedDestination {
        listed: Some(listed),
        names: None,
    }
}

fn subtitles(rows: &[RestoreGroupRow]) -> Vec<&str> {
    rows.iter().map(|r| r.subtitle.as_str()).collect()
}

fn codes(rows: &[RestoreGroupRow]) -> Vec<&str> {
    rows.iter().map(|r| r.group.as_str()).collect()
}

/// AC-M6-05-9 (a): (a1) a destination without unassigned, orphaned or not configured snapshots
/// shows no group; (a2) one unassigned snapshot shows only «Unassigned»; (a3) while loading,
/// «Unassigned» and «Orphaned» stay with «Loading…», since their count is not known yet; (a4)
/// when a destination could not be listed, a count of 0 is not known either: the groups stay
/// with the reason.
#[test]
fn ac_m6_05_9_groups_without_snapshots_hidden() {
    let empty = listing("d1", 0, false, Vec::new());
    assert!(
        group_rows(&[answered(&empty)], false).is_empty(),
        "(a1) no group with 0 snapshots"
    );
    let one = listing("d1", 1, false, Vec::new());
    assert_eq!(
        codes(&group_rows(&[answered(&one)], false)),
        vec!["unassigned"],
        "(a2)"
    );
    let loading = group_rows(
        &[
            answered(&empty),
            LoadedDestination {
                listed: None,
                names: None,
            },
        ],
        false,
    );
    assert_eq!(codes(&loading), vec!["unassigned", "orphaned"], "(a3) rows");
    assert!(
        loading
            .iter()
            .all(|r| r.subtitle == GuiText::LoadingSnapshots.text()),
        "(a3) subtitles: {:?}",
        subtitles(&loading)
    );
    let failed: Result<DestinationSnapshotsDto, String> = Err("NAS unreachable".to_string());
    let partial = group_rows(&[answered(&empty), answered(&failed)], false);
    assert_eq!(codes(&partial), vec!["unassigned", "orphaned"], "(a4) rows");
    assert!(
        partial.iter().all(|r| r.subtitle == "NAS unreachable"),
        "(a4) subtitles: {:?}",
        subtitles(&partial)
    );
}

/// AC-M6-05-9 (b): every group row has a second line that explains its term.
#[test]
fn ac_m6_05_9_group_explanations() {
    let all = listing("d1", 1, true, vec![backup("b1", 2, Some("alt"))]);
    let rows = group_rows(&[answered(&all)], false);
    assert_eq!(
        codes(&rows),
        vec!["unassigned", "orphaned", "described"],
        "all three groups"
    );
    assert_eq!(
        rows[0].explanation, "Snapshots without a unique Kestic tag, e.g. from a script",
        "(b) unassigned"
    );
    assert_eq!(
        rows[1].explanation, "Kestic snapshots of a backup that no longer exists anywhere",
        "(b) orphaned"
    );
    assert_eq!(
        rows[2].explanation, "Backups of other computers that you can take over",
        "(b) not configured here"
    );
}

/// AC-M6-05-9 (c): while this computer has no backup of its own, (c1) the backups of other
/// computers stand at the top, one row each, (c2) with their name, or a text for a backup
/// whose description cannot be read, (c3) with the number of snapshots and the computer, and
/// (c4) a click lists that backup of that destination; (c5) a backup without snapshots has no
/// row; (c6) the one row «Backups not configured here» is gone. (c7) With a backup of its own,
/// that row stays at the end instead.
#[test]
fn ac_m6_05_9_foreign_backups_on_top() {
    let all = listing(
        "d1",
        1,
        false,
        vec![
            backup("b1", 2, Some("alt")),
            backup("b2", 1, None),
            backup("b3", 0, Some("alt")),
        ],
    );
    let names: HashMap<String, String> = [("b1".to_string(), "Dokumente".to_string())].into();
    let loaded = [LoadedDestination {
        listed: Some(&all),
        names: Some(&names),
    }];
    let rows = group_rows(&loaded, true);
    assert_eq!(
        codes(&rows),
        vec!["described:d1:b1", "described:d1:b2", "unassigned"],
        "(c1), (c4), (c5), (c6)"
    );
    assert_eq!(rows[0].name, "Dokumente", "(c2) the name");
    assert_eq!(
        rows[1].name, "Backup without a readable description",
        "(c2) without a name"
    );
    assert_eq!(
        rows[0].subtitle, "2 snapshots from computer ‘alt’",
        "(c3) count and computer"
    );
    assert_eq!(rows[1].subtitle, "1 snapshot", "(c3) without a computer");
    assert_eq!(
        codes(&group_rows(&loaded, false)),
        vec!["unassigned", "described"],
        "(c7)"
    );
}

#[test]
fn unloaded_overview_shows_clickable_check_row_when_destinations_exist() {
    let unloaded = [LoadedDestination {
        listed: None,
        names: None,
    }];
    let rows = compute_group_rows(&unloaded, false, false);
    assert_eq!(
        codes(&rows),
        vec!["check_overview"],
        "unloaded destinations show single check_overview row"
    );
    assert_eq!(rows[0].icon_name, "view-refresh-symbolic");
    assert_eq!(rows[0].name, GuiText::CheckOtherSnapshots.text());
    assert_eq!(
        rows[0].subtitle,
        GuiText::CheckOtherSnapshotsSubtitle.text()
    );
    assert_eq!(rows[0].explanation, "");
    assert!(compute_group_rows(&[], false, false).is_empty());
    let loading = compute_group_rows(&unloaded, false, true);
    assert_eq!(codes(&loading), vec!["unassigned", "orphaned"]);
}

#[test]
fn partial_unloaded_overview_never_shows_loading_and_offers_check_row() {
    let empty = listing("d1", 0, false, Vec::new());
    let partial = [
        answered(&empty),
        LoadedDestination {
            listed: None,
            names: None,
        },
    ];
    let rows = compute_group_rows(&partial, false, false);
    assert_eq!(codes(&rows), vec!["check_overview"]);
    assert!(
        rows.iter()
            .all(|r| r.subtitle != GuiText::LoadingSnapshots.text())
    );
}
