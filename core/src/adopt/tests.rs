// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::clock::FakeClock;
use crate::model::{DestinationKind, RetentionPolicy, SnapshotId, Source};
use std::path::PathBuf;
use time::macros::datetime;

const OLD: &str = "aaaaaaaa";
const NEW: &str = "bbbbbbbb";
const OTHER: &str = "cccccccc";

const S1: &str = "00000001";
const S2: &str = "00000002";
const S3: &str = "00000003";
const S4: &str = "00000004";
const S5: &str = "00000005";
const S6: &str = "00000006";
const S7: &str = "00000007";
const M1: &str = "a0000001";
const M2: &str = "a0000002";

fn snap(id: &str, time: &str, host: &str, tags: &[&str]) -> ResticSnapshot {
    serde_json::from_value(serde_json::json!({
        "id": id,
        "time": time,
        "hostname": host,
        "paths": ["/home/u/Fotos"],
        "tags": tags,
    }))
    .expect("snapshot")
}

fn dest() -> Destination {
    Destination::new(
        "USB",
        DestinationKind::Local {
            path: PathBuf::from("/media/usb/repo"),
        },
    )
    .expect("dest")
}

fn backup_with(id: &str, adopted_from: Option<&str>) -> Backup {
    let mut backup = Backup::with_id(
        BackupId::parse(id).expect("id"),
        "Fotos",
        Source::folder(PathBuf::from("/home/u/Fotos")),
        dest().id,
    )
    .expect("backup");
    backup.adopted_from = adopted_from.map(|id| BackupId::parse(id).expect("id"));
    backup
}

fn repository() -> Vec<ResticSnapshot> {
    vec![
        snap(S1, "2026-12-01T10:00:00Z", "alt", &["kestic:aaaaaaaa"]),
        snap(M1, "2026-12-01T10:01:00Z", "alt", &["kestic-meta:aaaaaaaa"]),
        snap(
            S2,
            "2026-12-02T10:00:00Z",
            "alt",
            &["kestic:aaaaaaaa", "fotos"],
        ),
        snap(M2, "2026-12-02T10:01:00Z", "alt", &["kestic-meta:aaaaaaaa"]),
        snap(
            S3,
            "2026-12-03T10:00:00Z",
            "alt",
            &["kestic:aaaaaaaa", "kestic:cccccccc"],
        ),
        snap(S4, "2026-12-03T11:00:00Z", "other", &["kestic:cccccccc"]),
    ]
}

// AC-M6-05-6
#[test]
fn ac_m6_05_6_retag_spec() {
    let resolved = resolved();
    let ids = snapshots_to_retag(&repository(), &BackupId::parse(OLD).expect("id"));
    // (a) only the backup snapshots whose single backup ID is the old one, no metadata snapshot
    assert_eq!(
        ids,
        vec![
            SnapshotId::parse(S1).expect("s1"),
            SnapshotId::parse(S2).expect("s2"),
        ]
    );
    let specs = retag_specs(
        &BackupId::parse(OLD).expect("id"),
        &BackupId::parse(NEW).expect("id"),
        &ids,
        &dest(),
        &resolved,
        Path::new("kestic"),
    );
    // (b) one call removes the old and adds the new backup tag on exactly those snapshots
    assert_eq!(specs.len(), 1);
    assert_eq!(
        specs[0].subcommand_args,
        vec![
            "tag",
            "--remove",
            "kestic:aaaaaaaa",
            "--add",
            "kestic:bbbbbbbb",
            S1,
            S2
        ]
    );
}

// AC-M6-05-6 (a): a snapshot with a further `kestic:` tag, even one without an ID, is not moved,
// or it would end with two backup tags.
#[test]
fn ac_m6_05_6_snapshot_with_an_empty_backup_tag_is_not_retagged() {
    let snapshots = vec![
        snap(
            S1,
            "2026-12-01T10:00:00Z",
            "alt",
            &["kestic:aaaaaaaa", "kestic:"],
        ),
        snap(S2, "2026-12-02T10:00:00Z", "alt", &["kestic:aaaaaaaa"]),
    ];
    let ids = snapshots_to_retag(&snapshots, &BackupId::parse(OLD).expect("id"));
    // (a) only the snapshot whose single `kestic:` tag is the old one
    assert_eq!(ids, vec![SnapshotId::parse(S2).expect("s2")]);
}

fn resolved() -> ResolvedRestic {
    ResolvedRestic {
        binary: PathBuf::from("/usr/bin/restic"),
        version: semver::Version::new(0, 18, 0),
    }
}

// AC-M6-05-6: without snapshot IDs `restic tag` would change every snapshot of the repository.
#[test]
fn ac_m6_05_6_no_tag_call_without_snapshots() {
    let specs = retag_specs(
        &BackupId::parse(OLD).expect("id"),
        &BackupId::parse(NEW).expect("id"),
        &[],
        &dest(),
        &resolved(),
        Path::new("kestic"),
    );
    // (a) no call at all
    assert!(specs.is_empty());
}

// AC-M6-05-6 (b): a long history moves in calls that stay below the argument limit.
#[test]
fn ac_m6_05_6_long_history_is_split() {
    let ids: Vec<SnapshotId> = (0..2500)
        .map(|n| SnapshotId::parse_full(format!("{n:064x}")).expect("snapshot id"))
        .collect();
    let specs = retag_specs(
        &BackupId::parse(OLD).expect("id"),
        &BackupId::parse(NEW).expect("id"),
        &ids,
        &dest(),
        &resolved(),
        Path::new("kestic"),
    );
    // (a) three calls of at most RETAG_CHUNK IDs
    assert_eq!(specs.len(), 3);
    // (b) together they name every ID exactly once
    let named: Vec<&str> = specs
        .iter()
        .flat_map(|s| s.subcommand_args.iter().skip(5).map(String::as_str))
        .collect();
    assert_eq!(
        named,
        ids.iter().map(SnapshotId::as_str).collect::<Vec<_>>()
    );
    // (c) every call stays below 128 KiB of arguments
    assert!(
        specs
            .iter()
            .all(|s| s.subcommand_args.iter().map(String::len).sum::<usize>() < 128 * 1024)
    );
}

fn entry(candidate: AdoptionCandidate, adopted_from: Option<&str>) -> AdoptableBackup {
    let mut source = backup_with(candidate.id.as_str(), adopted_from);
    source.adopted_from = adopted_from.map(|id| BackupId::parse(id).expect("id"));
    AdoptableBackup {
        candidate,
        document: Ok(MetaBackup::of(&source)),
    }
}

fn candidate(id: &str, count: usize) -> AdoptionCandidate {
    AdoptionCandidate {
        id: BackupId::parse(id).expect("id"),
        meta_snapshot_id: SnapshotId::parse(format!("00{id}")).expect("meta snapshot id"),
        snapshot_count: count,
        latest_time: None,
        latest_hostname: None,
        latest_username: None,
        oldest_time: None,
        first_meta_time: None,
    }
}

fn timed(id: &str, count: usize, oldest: &str, first_meta: &str) -> AdoptionCandidate {
    AdoptionCandidate {
        oldest_time: Some(oldest.to_string()),
        first_meta_time: Some(first_meta.to_string()),
        ..candidate(id, count)
    }
}

fn listed(entries: &[AdoptableBackup]) -> Vec<&str> {
    entries.iter().map(|e| e.candidate.id.as_str()).collect()
}

// AC-M6-05-1 (a), AC-M6-05-5 (b)
#[test]
fn ac_m6_05_1_adopted_source_is_not_listed_again() {
    let snapshots = repository();
    let elsewhere = described_backups(&snapshots, &[]);
    // (a) without a backup that is or came from it, the described backup is adoptable
    assert_eq!(
        elsewhere.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(),
        vec![OLD]
    );
    // (b) with its newest metadata snapshot, its own snapshots and the newest of them
    let candidate = &elsewhere[0];
    assert_eq!(candidate.meta_snapshot_id.as_str(), M2);
    assert_eq!(candidate.snapshot_count, 2);
    assert_eq!(
        candidate.latest_time.as_deref(),
        Some("2026-12-02T10:00:00Z")
    );
    assert_eq!(candidate.latest_hostname.as_deref(), Some("alt"));
    // (c) on the computer that took it over, it is not listed again
    let here = [backup_with(NEW, Some(OLD))];
    let entries = vec![entry(elsewhere[0].clone(), None)];
    assert!(adoptable(entries.clone(), &here).is_empty());
    // (d) on a computer without the adopted backup it stays listed
    assert_eq!(listed(&adoptable(entries, &[])), vec![OLD]);
    // (e) a backup configured under the same ID is not described for adoption
    let configured = described_backups(&snapshots, &[backup_with(OLD, None)]);
    assert!(configured.is_empty(), "{configured:?}");
    // (f) an ID without a metadata snapshot is never adoptable
    assert!(!elsewhere.iter().any(|c| c.id.as_str() == OTHER));
}

// AC-M6-05-1 (a): the lineage of `adopted_from` hides related backups in both directions.
#[test]
fn ac_m6_05_1_lineage_hides_related_backups() {
    // (a) the computer that still holds the source does not see the backup taken over from it
    let on_source = adoptable(
        vec![entry(candidate(NEW, 2), Some(OLD))],
        &[backup_with(OLD, None)],
    );
    assert!(on_source.is_empty(), "{on_source:?}");
    // (b) a computer that took over a backup that was itself taken over hides the first one
    let chain = adoptable(
        vec![
            entry(candidate(OLD, 1), None),
            entry(candidate(NEW, 2), Some(OLD)),
        ],
        &[backup_with(OTHER, Some(NEW))],
    );
    assert!(chain.is_empty(), "{chain:?}");
    // (c) a backup without snapshots taken over from a listed one is hidden: a failed retag
    let ghost = adoptable(
        vec![
            entry(candidate(OLD, 3), None),
            entry(candidate(NEW, 0), Some(OLD)),
        ],
        &[],
    );
    assert_eq!(listed(&ghost), vec![OLD]);
    // (d) one with snapshots stays listed beside its source
    let both = adoptable(
        vec![
            entry(candidate(OLD, 3), None),
            entry(candidate(NEW, 1), Some(OLD)),
        ],
        &[],
    );
    assert_eq!(listed(&both), vec![OLD, NEW]);
    // (e) a source without snapshots left is hidden beside the listed backup taken over from it
    let emptied = adoptable(
        vec![
            entry(candidate(OLD, 0), None),
            entry(candidate(NEW, 2), Some(OLD)),
        ],
        &[],
    );
    assert_eq!(listed(&emptied), vec![NEW]);
}

// AC-M6-05-1: a document that does not validate is refused before anything is written.
#[test]
fn ac_m6_05_1_invalid_document_is_refused() {
    let mut document = MetaBackup::of(&backup_with(OLD, None));
    document.name = "  ".into();
    let refused = adopted_backup(
        &document,
        AdoptedAs {
            id: BackupId::parse(NEW).expect("id"),
            destination_id: dest().id,
            destination_removable: false,
            username: None,
            home: None,
        },
    );
    // (a) refused
    assert!(refused.is_err(), "{refused:?}");
}

// AC-M6-05-1 (b), F6: the source moves to the user's home.
#[test]
fn ac_m6_05_1_source_moves_to_the_users_home() {
    let mut source = backup_with(OLD, None);
    source.source = Source::folder(PathBuf::from("/home/alt/Dokumente"));
    let document = MetaBackup::of(&source);
    let adopted = adopted_backup(
        &document,
        AdoptedAs {
            id: BackupId::parse(NEW).expect("id"),
            destination_id: dest().id,
            destination_removable: false,
            username: Some("alt"),
            home: Some(Path::new("/home/neu")),
        },
    )
    .expect("adopted");
    // (a) mapped to the user's home
    assert_eq!(adopted.source.path, PathBuf::from("/home/neu/Dokumente"));
    // (b) a folder outside /home stays
    let mut outside = backup_with(OLD, None);
    outside.source = Source::folder(PathBuf::from("/srv/daten"));
    assert_eq!(
        mapped_source(
            &MetaBackup::of(&outside),
            Some("alt"),
            Some(Path::new("/home/neu"))
        )
        .path,
        PathBuf::from("/srv/daten")
    );
}

// AC-M6-05-1 (b)
#[test]
fn ac_m6_05_1_adopted_backup_keeps_the_definition() {
    let mut source = backup_with(OLD, None);
    source.retention = RetentionPolicy {
        keep_last: Some(3.into()),
        ..RetentionPolicy::default()
    };
    source.excludes.exclude_caches = true;
    let document = MetaBackup::of(&source);
    let target = DestinationId::generate().expect("dest id");
    let adopted = adopted_backup(
        &document,
        AdoptedAs {
            id: BackupId::parse(NEW).expect("id"),
            destination_id: target.clone(),
            destination_removable: false,
            username: None,
            home: None,
        },
    )
    .expect("ok");
    // (a) new ID, the destination it was taken over from, and where it came from
    assert_eq!(adopted.id.as_str(), NEW);
    assert_eq!(adopted.destination_id, target);
    assert_eq!(
        adopted.adopted_from.as_ref().map(BackupId::as_str),
        Some(OLD)
    );
    // (b) name, source, exclude rules, schedule and retention of the document
    assert_eq!(adopted.name, source.name);
    assert_eq!(adopted.source, source.source);
    assert_eq!(adopted.excludes, source.excludes);
    assert_eq!(adopted.schedule, source.schedule);
    assert_eq!(adopted.retention, source.retention);
}

// AC-M9-706-2 (b): `OnConnect` downgrades to `ManualOnly` only for non-removable destinations,
// while invalid `min_interval_hours` is rejected regardless of removability.
#[test]
fn ac_m9_706_2_adopted_on_connect_downgrades_only_on_non_removable() {
    let fixed_local = Destination::new(
        "Fixed",
        DestinationKind::Local {
            path: PathBuf::from("/srv/repo"),
        },
    )
    .expect("fixed local");
    let remote = Destination::new(
        "Remote",
        DestinationKind::Rest {
            url: "https://example.invalid/repo".to_string(),
            username: None,
        },
    )
    .expect("remote");
    let legacy_removable = dest();
    let mut flagged_removable = Destination::new(
        "FlaggedUsb",
        DestinationKind::Local {
            path: PathBuf::from("/srv/usb-repo"),
        },
    )
    .expect("flagged");
    flagged_removable.is_removable = true;

    assert!(!fixed_local.is_removable_or_legacy_media());
    assert!(!remote.is_removable_or_legacy_media());
    assert!(legacy_removable.is_removable_or_legacy_media());
    assert!(flagged_removable.is_removable_or_legacy_media());

    let mut source = backup_with(OLD, None);
    source.schedule = Schedule::OnConnect {
        min_interval_hours: 12,
    };
    let document = MetaBackup::of(&source);

    for non_rem in [&fixed_local, &remote] {
        let adopted = adopted_backup(
            &document,
            AdoptedAs {
                id: BackupId::parse(NEW).expect("id"),
                destination_id: non_rem.id.clone(),
                destination_removable: non_rem.is_removable_or_legacy_media(),
                username: None,
                home: None,
            },
        )
        .expect("non-removable adopt");
        assert_eq!(
            adopted.schedule,
            Schedule::ManualOnly,
            "non-removable destination {} must downgrade OnConnect to ManualOnly",
            non_rem.name
        );
    }

    for rem in [&legacy_removable, &flagged_removable] {
        let adopted = adopted_backup(
            &document,
            AdoptedAs {
                id: BackupId::parse(NEW).expect("id"),
                destination_id: rem.id.clone(),
                destination_removable: rem.is_removable_or_legacy_media(),
                username: None,
                home: None,
            },
        )
        .expect("removable adopt");
        assert_eq!(
            adopted.schedule,
            Schedule::OnConnect {
                min_interval_hours: 12
            },
            "removable destination {} must preserve OnConnect",
            rem.name
        );
    }

    for bad_hours in [0, 721] {
        let mut bad_doc = document.clone();
        bad_doc.schedule = Schedule::OnConnect {
            min_interval_hours: bad_hours,
        };
        for removable in [false, true] {
            let err = adopted_backup(
                &bad_doc,
                AdoptedAs {
                    id: BackupId::parse(NEW).expect("id"),
                    destination_id: fixed_local.id.clone(),
                    destination_removable: removable,
                    username: None,
                    home: None,
                },
            );
            assert!(
                err.is_err(),
                "invalid min_interval_hours={bad_hours} must be rejected (removable={removable})"
            );
        }
    }
}

// AC-M6-05-1 (a): an adoption whose move stopped half way is finished through its origin.
#[test]
fn ac_m6_05_1_unfinished_adoption_is_offered_through_its_origin() {
    // OLD still has a snapshot from before NEW's first metadata snapshot: the move did not finish
    let split = vec![
        entry(
            timed(OLD, 2, "2026-12-01T10:00:00Z", "2026-11-01T10:00:00Z"),
            None,
        ),
        entry(
            timed(NEW, 3, "2026-12-01T09:00:00Z", "2026-12-04T10:00:00Z"),
            Some(OLD),
        ),
    ];
    // (a) detected as unfinished
    assert!(is_unfinished_adoption(&split[1], &split[0].candidate));
    // (b) only the origin is offered, not the half-moved backup beside it
    assert_eq!(listed(&adoptable(split, &[])), vec![OLD]);
    // (c) a finished adoption elsewhere (OLD's snapshots all newer) stays listed beside OLD
    let finished = vec![
        entry(
            timed(OLD, 1, "2026-12-05T10:00:00Z", "2026-11-01T10:00:00Z"),
            None,
        ),
        entry(
            timed(NEW, 3, "2026-12-01T09:00:00Z", "2026-12-04T10:00:00Z"),
            Some(OLD),
        ),
    ];
    assert!(!is_unfinished_adoption(
        &finished[1],
        &finished[0].candidate
    ));
    assert_eq!(listed(&adoptable(finished, &[])), vec![OLD, NEW]);
}

const OFFER_NOW: OffsetDateTime = datetime!(2026-12-01 09:00:00 UTC);

fn offer_clock() -> FakeClock {
    FakeClock::new(OFFER_NOW)
}

/// AC-M6-05-3: the latest snapshot of `b1` is 3 days old and from host `alt`, this computer is
/// `neu`: taking it over warns that the other computer should stop running it. A snapshot a
/// minute short of 7 days, one ahead of the clock and one without a host warn too.
#[test]
fn ac_m6_05_3_recent_snapshot_of_another_host_warns() {
    let clock = offer_clock();
    assert!(
        adoption_warning(
            Some(OFFER_NOW - Duration::days(3)),
            Some("alt"),
            "neu",
            &clock
        ),
        "(b) 3 days, host alt on host neu"
    );
    assert!(
        adoption_warning(
            Some(OFFER_NOW - Duration::days(7) + Duration::minutes(1)),
            Some("alt"),
            "neu",
            &clock
        ),
        "younger than 7 days"
    );
    assert!(
        adoption_warning(
            Some(OFFER_NOW + Duration::hours(2)),
            Some("alt"),
            "neu",
            &clock
        ),
        "a time ahead of the clock counts as young"
    );
    assert!(
        adoption_warning(Some(OFFER_NOW - Duration::days(3)), None, "neu", &clock),
        "an unknown host counts as another one"
    );
    assert!(
        adoption_warning(Some(OFFER_NOW - Duration::days(3)), Some(""), "neu", &clock),
        "an empty host counts as another one"
    );
}

/// AC-M6-05-4: no warning when (a) the latest snapshot is 8 days old, or from the same host;
/// exactly 7 days and no time at all do not warn either.
#[test]
fn ac_m6_05_4_old_or_own_snapshot_does_not_warn() {
    let clock = offer_clock();
    assert!(
        !adoption_warning(
            Some(OFFER_NOW - Duration::days(8)),
            Some("alt"),
            "neu",
            &clock
        ),
        "(a) 8 days old"
    );
    assert!(
        !adoption_warning(
            Some(OFFER_NOW - Duration::days(3)),
            Some("neu"),
            "neu",
            &clock
        ),
        "(a) from the same host"
    );
    assert!(
        !adoption_warning(
            Some(OFFER_NOW - Duration::days(7)),
            Some("alt"),
            "neu",
            &clock
        ),
        "7 days is not younger than 7 days"
    );
    assert!(
        !adoption_warning(None, Some("alt"), "neu", &clock),
        "no time, nothing to judge"
    );
}

/// AC-M6-05-7 (a): the summary counts the snapshots without metadata snapshots, the Kestic
/// backups per host and the snapshots without exactly one Kestic backup ID.
#[test]
fn ac_m6_05_7_summary_counts() {
    let snapshots = vec![
        snap(S1, "2026-11-01T03:00:00Z", "alt", &["kestic:aaaaaaaa"]),
        snap(S2, "2026-11-02T03:00:00Z", "alt", &["kestic:aaaaaaaa"]),
        snap(S3, "2026-11-03T03:00:00Z", "alt", &["kestic:bbbbbbbb"]),
        snap(S4, "2026-11-03T03:00:00Z", "alt", &["kestic-meta:aaaaaaaa"]),
        snap(S5, "2026-11-04T03:00:00Z", "neu", &["kestic:cccccccc"]),
        snap(S6, "2026-11-05T03:00:00Z", "alt", &[]),
        snap(S7, "2026-11-06T03:00:00Z", "neu", &["script"]),
    ];
    let summary = summarize_repository(&snapshots);
    assert_eq!(
        summary.snapshot_count, 6,
        "(a) snapshots without the metadata snapshot"
    );
    assert_eq!(
        summary.hosts,
        vec![
            HostBackups {
                hostname: "alt".to_string(),
                backup_count: 2,
            },
            HostBackups {
                hostname: "neu".to_string(),
                backup_count: 1,
            },
        ],
        "(a) Kestic backups per host"
    );
    assert_eq!(
        summary.untagged_count, 2,
        "(a) snapshots without a Kestic tag"
    );
    assert_eq!(
        summarize_repository(&[]),
        RepositorySummary::default(),
        "an empty repository"
    );
}

/// AC-M6-05-7 (a): every class of tags counts in exactly one place: a metadata snapshot
/// nowhere, one backup ID for that backup, several IDs, an empty `kestic:` tag or foreign tags
/// as without a Kestic tag.
#[test]
fn ac_m6_05_7_summary_tag_classes() {
    let snapshots = vec![
        snap(S1, "2026-11-01T03:00:00Z", "alt", &[]),
        snap(S2, "2026-11-01T03:00:00Z", "alt", &["kestic:aaaaaaaa"]),
        snap(
            S3,
            "2026-11-01T03:00:00Z",
            "alt",
            &["kestic:aaaaaaaa", "kestic:bbbbbbbb"],
        ),
        snap(S4, "2026-11-01T03:00:00Z", "alt", &["kestic:"]),
        snap(S5, "2026-11-01T03:00:00Z", "alt", &["kestic-meta:aaaaaaaa"]),
        snap(
            S6,
            "2026-11-01T03:00:00Z",
            "alt",
            &["kestic:aaaaaaaa", "kestic-meta:bbbbbbbb"],
        ),
        snap(S7, "2026-11-01T03:00:00Z", "alt", &["restic-user-tag"]),
    ];
    let summary = summarize_repository(&snapshots);
    assert_eq!(
        summary.snapshot_count, 5,
        "two metadata snapshots do not count"
    );
    assert_eq!(
        summary.untagged_count, 4,
        "no, several, empty or foreign tags"
    );
    assert_eq!(
        summary.hosts,
        vec![HostBackups {
            hostname: "alt".to_string(),
            backup_count: 1,
        }],
        "one backup with a unique ID"
    );
}

/// AC-M6-05-7 (a): a backup taken over keeps its older snapshots of the other computer; it
/// counts once, under the host of its newest snapshot.
#[test]
fn ac_m6_05_7_summary_counts_a_backup_once() {
    let snapshots = vec![
        snap(S1, "2026-11-01T03:00:00Z", "alt", &["kestic:aaaaaaaa"]),
        snap(S2, "2026-11-09T03:00:00Z", "neu", &["kestic:aaaaaaaa"]),
        snap(S3, "2026-11-05T03:00:00Z", "alt", &["kestic:aaaaaaaa"]),
    ];
    assert_eq!(
        summarize_repository(&snapshots).hosts,
        vec![HostBackups {
            hostname: "neu".to_string(),
            backup_count: 1,
        }],
        "counted once, for the host of the newest snapshot"
    );
}

/// AC-M6-05-7 (c): any snapshot of another host, also an untagged or metadata one, one without a
/// host name or with a host differing only in case, makes the repository shared; only own
/// snapshots do not.
#[test]
fn ac_m6_05_7_other_host_detected() {
    let own = snap(S1, "2026-11-01T03:00:00Z", "neu", &["kestic:aaaaaaaa"]);
    let untagged_alt = snap(S2, "2026-11-01T03:00:00Z", "alt", &[]);
    let meta_alt = snap(S3, "2026-11-01T03:00:00Z", "alt", &["kestic-meta:aaaaaaaa"]);
    let nameless = snap(S4, "2026-11-01T03:00:00Z", "", &["kestic:aaaaaaaa"]);
    let upper = snap(S5, "2026-11-01T03:00:00Z", "NEU", &["kestic:aaaaaaaa"]);
    let mut hostless = own.clone();
    hostless.hostname = None;
    assert!(!has_other_host(&[], "neu"), "an empty repository");
    assert!(
        !has_other_host(std::slice::from_ref(&own), "neu"),
        "only own snapshots"
    );
    assert!(
        has_other_host(&[own.clone(), untagged_alt], "neu"),
        "an untagged snapshot of another host"
    );
    assert!(
        has_other_host(&[own.clone(), meta_alt], "neu"),
        "a metadata snapshot of another host"
    );
    assert!(
        has_other_host(&[own.clone(), nameless], "neu"),
        "a snapshot with an empty host name"
    );
    assert!(
        has_other_host(&[own.clone(), hostless], "neu"),
        "a snapshot without a host name"
    );
    assert!(
        has_other_host(&[own, upper], "neu"),
        "a host differing in case"
    );
}

/// AC-M7-511-6 (b): `is_known_backup_id` and `find_known_backup_id` detect both configured IDs
/// and `adopted_from` origin IDs.
#[test]
fn ac_511_6_known_backup_id_deduplication() {
    let b1 = backup_with(OLD, Some(OTHER));
    let configured = vec![b1];
    let old_id = BackupId::parse(OLD).expect("old");
    let other_id = BackupId::parse(OTHER).expect("other");
    let fresh_id = BackupId::parse(NEW).expect("new");

    assert!(is_known_backup_id(&configured, &old_id));
    assert!(is_known_backup_id(&configured, &other_id));
    assert!(!is_known_backup_id(&configured, &fresh_id));

    assert_eq!(
        find_known_backup_id(&configured, &[fresh_id.clone(), other_id.clone()]),
        Some(&other_id)
    );
    assert_eq!(find_known_backup_id(&configured, &[fresh_id]), None);
}
