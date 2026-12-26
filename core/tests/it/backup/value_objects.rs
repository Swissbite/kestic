// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Integration tests for Issue #528 (Domain model Value Objects and ubiquitous-language hygiene):
//! `AC-M7-528-1` through `AC-M7-528-5`.

use kestic_core::clock::FakeClock;
use kestic_core::excludes::{ExcludeMatchSource, ExcludeRules, evaluate_exclude_path};
use kestic_core::keys::flow::{Staying, StayingAccess};
use kestic_core::keys::list::KeyList;
use kestic_core::keys::recovery_kit::OldKit;
use kestic_core::meta_snapshot::MetaKeys;
use kestic_core::model::{
    ActiveRecoveryKit, Backup, BackupId, Destination, DestinationId, DestinationKind, KeepCount,
    KeyId, KeyOwner, MaintenanceEntrySchedule, MaintenanceSchedule, NthWeekday, OfferToken,
    PendingKeyRemoval, RecoveryKitState, ResticDuration, RetentionPolicy, RetentionReach, Run,
    RunStats, Schedule, SnapshotId, Source, TimeOfDay, Weekday,
};
use kestic_core::restore::{
    EntryKind, RestorePlan, RestoreTargetKind, normalize_selection, plan_restore,
};
use kestic_core::retention::form::{DurationUnit, RetentionForm};
use kestic_core::retention::sim::RetentionRule;
use kestic_core::run::history::RunHistory;
use kestic_core::schedule::form::{ScheduleDraft, ScheduleDraftError};
use kestic_core::secrets::{
    FileSecretStore, InMemorySecretStore, SecretKind, SecretStore, SecretValue,
};
use kestic_core::snapshot::ResticSnapshot;
use kestic_core::snapshot::presence::expected_snapshots;
use kestic_test_support::workspace::workspace_root;
use rusqlite::Connection;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use tempfile::TempDir;
use time::macros::datetime;

fn hex64(ch: char) -> String {
    std::iter::repeat_n(ch, 64).collect()
}

/// AC-M7-528-1 (a): `SnapshotId` enforces 8..=64 lowercase hex (`parse`, `parse_full`, `as_str`,
/// `short`, `is_full`) across `RunStats`, `ResticSnapshot`, and `RestorePlan` with full JSON
/// compatibility.
#[test]
fn ac_m7_528_1_a_snapshot_id_invariants_and_wire_compat() {
    let full_hex = hex64('a');
    let full_snap = SnapshotId::parse_full(&full_hex).expect("valid 64-hex snapshot id");
    assert!(full_snap.is_full(), "(a) 64-hex snapshot id is full");
    assert_eq!(full_snap.as_str(), full_hex, "(a) full as_str");
    assert_eq!(full_snap.short(), "aaaaaaaa", "(a) short prefix is 8 chars");

    let abbr_snap = SnapshotId::parse("deadbeef").expect("valid 8-hex abbreviated snapshot id");
    assert!(!abbr_snap.is_full(), "(a) 8-hex snapshot id is abbreviated");
    assert!(
        SnapshotId::parse_full("deadbeef").is_err(),
        "(a) parse_full rejects abbreviated snapshot id"
    );
    let upper = hex64('A');
    let too_long = format!("{}a", hex64('b'));
    for invalid in ["", "abc1234", &upper, "gggggggg", &too_long] {
        assert!(
            SnapshotId::parse(invalid).is_err(),
            "(a) invalid snapshot id must be rejected: {invalid:?}"
        );
    }

    // `RunStats` maps JSON `""` and `null` to `None`, and parses valid snapshot IDs.
    let empty_stats: RunStats =
        serde_json::from_str(r#"{"snapshot_id":""}"#).expect("empty snapshot_id -> None");
    assert_eq!(empty_stats.snapshot_id, None, "(a) RunStats \"\" -> None");
    let null_stats: RunStats =
        serde_json::from_str(r#"{"snapshot_id":null}"#).expect("null snapshot_id -> None");
    assert_eq!(null_stats.snapshot_id, None, "(a) RunStats null -> None");
    let filled_stats: RunStats =
        serde_json::from_str(&format!(r#"{{"snapshot_id":"{full_hex}"}}"#))
            .expect("valid snapshot_id on RunStats");
    assert_eq!(
        filled_stats.snapshot_id,
        Some(full_snap.clone()),
        "(a) RunStats deserializes SnapshotId"
    );
    assert!(
        serde_json::from_str::<RunStats>(r#"{"snapshot_id":"NOT-HEX!"}"#).is_err(),
        "(a) RunStats rejects invalid snapshot_id"
    );

    // `ResticSnapshot` deserializes `SnapshotId` and rejects malformed IDs.
    let restic_snap: ResticSnapshot = serde_json::from_value(serde_json::json!({
        "id": full_hex,
        "short_id": "aaaaaaaa",
        "time": "2026-12-01T10:00:00Z",
        "paths": ["/home/alice"],
        "hostname": "laptop",
    }))
    .expect("valid ResticSnapshot");
    assert_eq!(restic_snap.id, full_snap, "(a) ResticSnapshot.id");
    assert!(
        serde_json::from_value::<ResticSnapshot>(serde_json::json!({
            "id": "short",
            "time": "2026-12-01T10:00:00Z",
        }))
        .is_err(),
        "(a) ResticSnapshot rejects invalid id"
    );

    // `RestorePlan` serde round-trip preserves `SnapshotId`.
    let sel = normalize_selection(&["/home/alice/doc.txt".to_string()]).expect("sel");
    let plan = plan_restore(
        full_snap.clone(),
        &sel,
        EntryKind::Other,
        RestoreTargetKind::NewFolder,
    )
    .expect("plan");
    let plan_json = serde_json::to_string(&plan).expect("serialize RestorePlan");
    let plan_rt: RestorePlan = serde_json::from_str(&plan_json).expect("deserialize RestorePlan");
    assert_eq!(plan_rt, plan, "(a) RestorePlan serde round-trip");
    assert_eq!(
        plan_rt.snapshot_id, full_snap,
        "(a) RestorePlan.snapshot_id"
    );

    verify_expected_snapshot_and_sqlite_compat(&full_snap);
}

fn verify_expected_snapshot_and_sqlite_compat(full_snap: &SnapshotId) {
    // `ExpectedSnapshot.snapshot_id` carries `SnapshotId` from the newest successful backup run.
    let clock = FakeClock::new(datetime!(2026-12-01 10:00:00 UTC));
    let dest_id = DestinationId::parse("destaaaa").expect("dest id");
    let backup = Backup::with_id(
        BackupId::parse("backaaaa").expect("backup id"),
        "Docs",
        Source::folder(PathBuf::from("/home/alice/docs")),
        dest_id.clone(),
    )
    .expect("backup");
    let mut ok_run = Run::new_backup(&clock, &backup).expect("new backup run");
    ok_run
        .set_backup_stats(RunStats {
            files_new: 3,
            snapshot_id: Some(full_snap.clone()),
            ..RunStats::default()
        })
        .expect("set backup stats");
    ok_run.finish_ok(&clock, Some(0)).expect("finish ok");
    let expected = expected_snapshots(std::slice::from_ref(&ok_run), [&backup.id], &dest_id);
    assert_eq!(expected.len(), 1, "(a) one ExpectedSnapshot returned");
    assert_eq!(
        &expected[0].snapshot_id, full_snap,
        "(a) ExpectedSnapshot.snapshot_id matches RunStats.snapshot_id"
    );

    // SQLite `RunHistory` round-trips valid `SnapshotId` and tolerates legacy empty or
    // redacted `snapshot_id` values in `runs.stats_json` without dropping runs on startup.
    let tmp = TempDir::new().expect("tempdir");
    let mut history = RunHistory::open(tmp.path()).expect("open RunHistory");
    let mut redacted_run = Run::new_backup(&clock, &backup).expect("redacted run");
    redacted_run
        .set_backup_stats(RunStats::default())
        .expect("set redacted stats");
    redacted_run
        .finish_ok(&clock, Some(0))
        .expect("finish redacted");
    let mut empty_run = Run::new_backup(&clock, &backup).expect("empty run");
    empty_run
        .set_backup_stats(RunStats::default())
        .expect("set empty stats");
    empty_run.finish_ok(&clock, Some(0)).expect("finish empty");
    history.upsert_run(&ok_run, &[]).expect("upsert ok");
    history
        .upsert_run(&redacted_run, &[])
        .expect("upsert redacted");
    history.upsert_run(&empty_run, &[]).expect("upsert empty");
    drop(history);

    let raw_conn = Connection::open(tmp.path().join("history.db")).expect("open raw sqlite");
    raw_conn
        .execute(
            "UPDATE runs SET stats_json = ?1 WHERE id = ?2",
            rusqlite::params![
                r#"{"files_new":1,"snapshot_id":"a1b2***REDACTED***cccccccccccccccccccccccccccccccccccccccccccccc"}"#,
                redacted_run.id().as_str()
            ],
        )
        .expect("inject legacy redacted snapshot_id");
    raw_conn
        .execute(
            "UPDATE runs SET stats_json = ?1 WHERE id = ?2",
            rusqlite::params![
                r#"{"files_new":2,"snapshot_id":""}"#,
                empty_run.id().as_str()
            ],
        )
        .expect("inject legacy empty snapshot_id");
    drop(raw_conn);

    let reopened = RunHistory::open(tmp.path()).expect("reopen RunHistory");
    let all_runs = reopened
        .list_runs()
        .expect("(a) list_runs must tolerate legacy SQLite stats_json");
    assert_eq!(
        all_runs.len(),
        3,
        "(a) list_runs preserves all 3 rows including legacy redacted/empty snapshot_id"
    );
    assert_eq!(
        reopened
            .get_run(ok_run.id())
            .expect("get ok")
            .expect("ok present")
            .stats()
            .expect("ok stats")
            .snapshot_id
            .as_ref(),
        Some(full_snap),
        "(a) valid SnapshotId round-trips through SQLite"
    );
    let redacted_loaded = reopened
        .get_run(redacted_run.id())
        .expect("get redacted")
        .expect("redacted present");
    assert_eq!(
        redacted_loaded.stats().expect("redacted stats").snapshot_id,
        None,
        "(a) legacy redacted snapshot_id degrades to None"
    );
    assert_eq!(
        redacted_loaded.stats().expect("redacted stats").files_new,
        1,
        "(a) other RunStats fields survive legacy redacted snapshot_id"
    );
    assert_eq!(
        reopened
            .get_run(empty_run.id())
            .expect("get empty")
            .expect("empty present")
            .stats()
            .expect("empty stats")
            .snapshot_id,
        None,
        "(a) legacy empty snapshot_id degrades to None"
    );
}

/// AC-M7-528-1 (b), (c): `KeyId` enforces strictly 64 lowercase hex on `KeyEntry`,
/// `ActiveRecoveryKit`, `PendingKeyRemoval`, and `MetaKeys`; `KeyOwner` enforces `{ user, host }`
/// with no `@` in host and round-trips `"user@host"` across JSON and TOML on `Destination`.
#[test]
fn ac_m7_528_1_b_c_key_id_and_key_owner_invariants_and_wire_compat() {
    // (b) KeyId enforces strictly 64 lowercase hex characters.
    let key1_hex = hex64('1');
    let key2_hex = hex64('2');
    let key1 = KeyId::parse(&key1_hex).expect("valid 64-hex key id");
    let key2 = KeyId::parse(&key2_hex).expect("valid second 64-hex key id");
    assert_eq!(key1.as_str(), key1_hex, "(b) as_str");
    assert_eq!(key1.short(), "11111111…", "(b) short key id");
    let upper = hex64('A');
    let too_long = format!("{key1_hex}1");
    let non_hex = "g".repeat(64);
    for invalid in ["", "11111111", &upper, &too_long, &non_hex] {
        assert!(
            KeyId::parse(invalid).is_err(),
            "(b) invalid key id must be rejected: {invalid:?}"
        );
    }

    // `MetaKeys` serde round-trip and rejection of invalid key IDs.
    let meta_keys = MetaKeys {
        daily_key_id: Some(key1.clone()),
        recovery_key_id: Some(key2.clone()),
    };
    let meta_json = serde_json::to_string(&meta_keys).expect("serialize MetaKeys");
    let meta_rt: MetaKeys = serde_json::from_str(&meta_json).expect("deserialize MetaKeys");
    assert_eq!(meta_rt, meta_keys, "(b) MetaKeys round-trip");
    assert!(
        serde_json::from_str::<MetaKeys>(r#"{"daily_key_id":"short","recovery_key_id":null}"#)
            .is_err(),
        "(b) MetaKeys rejects short key_id"
    );

    // `KeyList::parse` produces typed `KeyEntry.{id, owner}`.
    let key_list_json = serde_json::json!([{
        "id": key1_hex,
        "userName": "alice@corp",
        "hostName": "nas",
        "created": "2026-12-01 10:00:00",
        "current": true
    }])
    .to_string();
    let parsed_list = KeyList::parse(&key_list_json).expect("valid KeyList");
    assert_eq!(parsed_list.current().id, key1, "(b) KeyEntry.id");
    assert_eq!(
        parsed_list.current().owner,
        KeyOwner::new("alice@corp", "nas").expect("owner"),
        "(c) KeyEntry.owner"
    );

    // (c) KeyOwner structured { user, host } round-trips "user@host" including '@' in user,
    // rejects '@' in host and missing '@'.
    let owner = KeyOwner::new("alice@corp", "nas").expect("user with @ allowed");
    assert_eq!(owner.user(), "alice@corp", "(c) user preserved");
    assert_eq!(owner.host(), "nas", "(c) host preserved");
    assert_eq!(
        owner.to_string(),
        "alice@corp@nas",
        "(c) Display formats user@host"
    );
    let owner_rt: KeyOwner =
        serde_json::from_str(&serde_json::to_string(&owner).expect("serialize KeyOwner"))
            .expect("deserialize KeyOwner");
    assert_eq!(owner_rt, owner, "(c) JSON round-trip splits at last @");
    for bad_owner in ["no-at-sign", "@", " @ ", ""] {
        assert!(
            KeyOwner::parse(bad_owner).is_err(),
            "(c) invalid KeyOwner rejected: {bad_owner:?}"
        );
    }
    assert!(
        KeyOwner::new("alice", "bad@host").is_err(),
        "(c) @ in host must be rejected"
    );
    assert!(
        KeyOwner::new("", "").is_err(),
        "(c) empty user and empty host must be rejected"
    );
    assert!(
        KeyOwner::new("   ", "  ").is_err(),
        "(c) blank user and blank host must be rejected"
    );
    let empty_owner_json = serde_json::json!([{
        "id": key1_hex,
        "userName": "",
        "hostName": "",
        "created": "2026-12-01 10:00:00",
        "current": true
    }])
    .to_string();
    assert!(
        KeyList::parse(&empty_owner_json).is_err(),
        "(c) KeyList::parse rejects entry with empty userName and hostName"
    );

    // Public `Staying.id` and `OldKit.id` carry typed `KeyId`.
    let staying = Staying {
        id: key1.clone(),
        access: StayingAccess::Stored,
    };
    assert_eq!(staying.id, key1, "(b) Staying.id is typed KeyId");
    let pending_owner = KeyOwner::new("bob@org", "box").expect("pending owner");
    let old_kit = OldKit {
        id: key2.clone(),
        owner: pending_owner.clone(),
        created: "2026-11-01 09:00:00".to_string(),
    };
    assert_eq!(old_kit.id, key2, "(b) OldKit.id is typed KeyId");
    assert_eq!(
        old_kit.pending().key_id,
        key2,
        "(b) OldKit::pending preserves typed KeyId"
    );

    // ActiveRecoveryKit & PendingKeyRemoval round-trip via Destination JSON and TOML.
    let mut dest = Destination::with_id(
        DestinationId::parse("destaaaa").expect("id"),
        "NAS",
        DestinationKind::Local {
            path: "/srv/repo".into(),
        },
    )
    .expect("dest");
    dest.recovery_kit = Some(RecoveryKitState {
        active: Some(ActiveRecoveryKit {
            key_id: key1,
            created: Some("2026-12-01 10:00:00".to_string()),
            owner: Some(owner),
        }),
        pending_removal: Some(PendingKeyRemoval {
            key_id: key2,
            owner: pending_owner,
            created: "2026-11-01 09:00:00".to_string(),
        }),
    });

    let dest_json = serde_json::to_value(&dest).expect("serialize Destination JSON");
    assert_eq!(
        dest_json["recovery_kit_key_id"], key1_hex,
        "(b) flat JSON key_id"
    );
    assert_eq!(
        dest_json["recovery_kit_user_host"], "alice@corp@nas",
        "(c) flat JSON user_host"
    );
    let dest_from_json: Destination =
        serde_json::from_value(dest_json).expect("deserialize Destination JSON");
    assert_eq!(dest_from_json, dest, "(b)/(c) Destination JSON round-trip");

    let dest_toml = toml::to_string(&dest).expect("serialize Destination TOML");
    assert!(
        dest_toml.contains("recovery_kit_user_host = \"alice@corp@nas\""),
        "(c) flat TOML user_host:\n{dest_toml}"
    );
    let dest_from_toml: Destination =
        toml::from_str(&dest_toml).expect("deserialize Destination TOML");
    assert_eq!(dest_from_toml, dest, "(b)/(c) Destination TOML round-trip");
}

/// AC-M7-528-2 (a), (b), (c): `TimeOfDay` (flattened `hour`/`minute` in JSON and TOML across all
/// `Schedule` and `MaintenanceEntrySchedule` variants), `Schedule::Weekly` (`Weekday` with legacy
/// ISO integer compatibility), and `Schedule::EveryNDays` (`jiff::civil::Date` + `ScheduleDraft`).
#[test]
fn ac_m7_528_2_schedule_value_objects_and_compat() {
    // (a) TimeOfDay validates 00:00..=23:59 and flattens hour/minute in JSON and TOML.
    let t = TimeOfDay::new(23, 59).expect("23:59 valid");
    assert_eq!((t.hour(), t.minute()), (23, 59), "(a) hour/minute getters");
    assert_eq!(t.to_string(), "23:59", "(a) Display");
    assert!(TimeOfDay::new(24, 0).is_err(), "(a) hour 24 rejected");
    assert!(TimeOfDay::new(12, 60).is_err(), "(a) minute 60 rejected");
    assert!(
        serde_json::from_str::<TimeOfDay>(r#"{"hour":24,"minute":0}"#).is_err(),
        "(a) invalid TimeOfDay JSON rejected"
    );

    let schedules = [
        Schedule::Daily { time: t },
        Schedule::SpecificWeekdays {
            weekdays: vec![Weekday::Monday, Weekday::Friday],
            time: t,
        },
        Schedule::Weekly {
            weekday: Weekday::Sunday,
            time: t,
        },
        Schedule::EveryNDays {
            interval_days: 3,
            start_date: jiff::civil::date(2026, 12, 1),
            time: t,
        },
    ];
    for sched in &schedules {
        let jv = serde_json::to_value(sched).expect("serialize Schedule JSON");
        assert_eq!(jv["hour"], 23, "(a) JSON flattened hour for {sched:?}");
        assert_eq!(jv["minute"], 59, "(a) JSON flattened minute for {sched:?}");
        assert!(
            jv.get("time").is_none(),
            "(a) no nested time object in JSON"
        );
        let rt_json: Schedule = serde_json::from_value(jv).expect("deserialize Schedule JSON");
        assert_eq!(&rt_json, sched, "(a) Schedule JSON round-trip");

        let toml_str = toml::to_string(sched).expect("serialize Schedule TOML");
        assert!(
            toml_str.contains("hour = 23") && toml_str.contains("minute = 59"),
            "(a) TOML flattened hour/minute:\n{toml_str}"
        );
        let rt_toml: Schedule = toml::from_str(&toml_str).expect("deserialize Schedule TOML");
        assert_eq!(&rt_toml, sched, "(a) Schedule TOML round-trip");
    }

    let maint_entries = [
        MaintenanceEntrySchedule::Daily { time: t },
        MaintenanceEntrySchedule::Weekly {
            weekday: Weekday::Wednesday,
            time: t,
        },
        MaintenanceEntrySchedule::Monthly {
            nth: NthWeekday::First,
            weekday: Weekday::Sunday,
            time: t,
        },
    ];
    for entry in &maint_entries {
        let jv = serde_json::to_value(entry).expect("serialize MaintenanceEntrySchedule JSON");
        assert_eq!(jv["hour"], 23, "(a) maintenance JSON flattened hour");
        assert_eq!(jv["minute"], 59, "(a) maintenance JSON flattened minute");
        let rt_json: MaintenanceEntrySchedule =
            serde_json::from_value(jv).expect("deserialize MaintenanceEntrySchedule JSON");
        assert_eq!(&rt_json, entry, "(a) maintenance JSON round-trip");

        let toml_str = toml::to_string(entry).expect("serialize MaintenanceEntrySchedule TOML");
        assert!(
            toml_str.contains("hour = 23") && toml_str.contains("minute = 59"),
            "(a) maintenance TOML flattened hour/minute:\n{toml_str}"
        );
        let rt_toml: MaintenanceEntrySchedule =
            toml::from_str(&toml_str).expect("deserialize MaintenanceEntrySchedule TOML");
        assert_eq!(&rt_toml, entry, "(a) maintenance TOML round-trip");
    }

    // (b) Schedule::Weekly serializes "sunday" and deserializes both "sunday" and legacy ISO 7,
    // rejecting 0 and 8.
    let weekly = Schedule::Weekly {
        weekday: Weekday::Sunday,
        time: TimeOfDay::NOON,
    };
    let weekly_json = serde_json::to_value(&weekly).expect("weekly JSON");
    assert_eq!(weekly_json["weekday"], "sunday", "(b) snake_case weekday");
    let from_str: Schedule =
        serde_json::from_str(r#"{"kind":"weekly","weekday":"sunday","hour":12,"minute":0}"#)
            .expect("(b) snake_case weekly");
    let from_iso_json: Schedule =
        serde_json::from_str(r#"{"kind":"weekly","weekday":7,"hour":12,"minute":0}"#)
            .expect("(b) legacy ISO int 7 JSON");
    let from_iso_toml: Schedule =
        toml::from_str("kind = \"weekly\"\nweekday = 7\nhour = 12\nminute = 0\n")
            .expect("(b) legacy ISO int 7 TOML");
    assert_eq!(from_str, weekly, "(b) snake_case matches");
    assert_eq!(from_iso_json, weekly, "(b) legacy ISO 7 JSON matches");
    assert_eq!(from_iso_toml, weekly, "(b) legacy ISO 7 TOML matches");
    for invalid_day in [0, 8] {
        let bad = format!(r#"{{"kind":"weekly","weekday":{invalid_day},"hour":12,"minute":0}}"#);
        assert!(
            serde_json::from_str::<Schedule>(&bad).is_err(),
            "(b) invalid ISO weekday {invalid_day} must be rejected"
        );
    }

    // (c) Schedule::EveryNDays uses jiff::civil::Date and ScheduleDraft validates invalid dates.
    let every_n = Schedule::EveryNDays {
        interval_days: 5,
        start_date: jiff::civil::date(2026, 12, 1),
        time: TimeOfDay::new(8, 30).expect("valid time"),
    };
    let every_json = serde_json::to_value(&every_n).expect("every_n JSON");
    assert_eq!(
        every_json["start_date"], "2026-12-01",
        "(c) YYYY-MM-DD JSON"
    );
    assert!(
        serde_json::from_str::<Schedule>(
            r#"{"kind":"every_n_days","interval_days":5,"start_date":"2026-02-30","hour":8,"minute":30}"#
        )
        .is_err(),
        "(c) invalid start_date rejected on Schedule deserialize"
    );

    let bad_draft = ScheduleDraft::EveryNDays {
        interval_days: 5,
        start_date: "2026-02-30".to_string(),
        hour: 8,
        minute: 30,
    };
    assert_eq!(
        bad_draft.validate_into_schedule(),
        Err(ScheduleDraftError::InvalidStartDate),
        "(c) ScheduleDraft reports InvalidStartDate"
    );
    let ok_draft = ScheduleDraft::from_schedule(&every_n);
    assert_eq!(
        ok_draft.validate_into_schedule(),
        Ok(every_n),
        "(c) ScheduleDraft round-trips valid Schedule"
    );
}

/// AC-M7-528-3 (a), (b): `RetentionPolicy.keep_within*` stores single-parsed
/// `Option<ResticDuration>`, rejecting invalid/zero durations on deserialize, and `as_days`,
/// `reach`, `to_forget_args`, `RetentionForm`, and `RetentionRule::duration_in` consume
/// `ResticDuration` directly.
#[test]
fn ac_m7_528_3_retention_policy_restic_duration_single_parse() {
    // (a) null and "" -> None, " 48h " trimmed, "30x"/"0d" rejected on JSON and TOML deserialize.
    let empty_and_trimmed: RetentionPolicy = serde_json::from_str(
        r#"{
            "keep_within": null,
            "keep_within_hourly": "",
            "keep_within_daily": "   ",
            "keep_within_weekly": " 48h "
        }"#,
    )
    .expect("(a) null/blank -> None and trimmed duration");
    assert_eq!(empty_and_trimmed.keep_within, None, "(a) null -> None");
    assert_eq!(
        empty_and_trimmed.keep_within_hourly, None,
        "(a) empty string -> None"
    );
    assert_eq!(
        empty_and_trimmed.keep_within_daily, None,
        "(a) blank string -> None"
    );
    assert_eq!(
        empty_and_trimmed.keep_within_weekly,
        Some(ResticDuration::parse("48h").expect("48h")),
        "(a) trimmed \" 48h \""
    );

    for bad in ["30x", "0d", "0y0m0d0h", "-5d"] {
        let bad_json = format!(r#"{{"keep_within":"{bad}"}}"#);
        assert!(
            serde_json::from_str::<RetentionPolicy>(&bad_json).is_err(),
            "(a) JSON must reject invalid duration {bad:?}"
        );
        let bad_toml = format!("keep_within = \"{bad}\"\n");
        assert!(
            toml::from_str::<RetentionPolicy>(&bad_toml).is_err(),
            "(a) TOML must reject invalid duration {bad:?}"
        );
    }

    // (b) as_days, reach, to_forget_args, TOML/JSON round-trip, RetentionForm, RetentionRule::duration_in.
    let compound = ResticDuration::parse("1y6m").expect("1y6m");
    let weekly = ResticDuration::parse("14d").expect("14d");
    let hourly = ResticDuration::parse("36h").expect("36h");
    assert_eq!(compound.as_days(), 545, "(b) 1y6m == 545 days");
    assert_eq!(hourly.as_days(), 2, "(b) 36h rounds up to 2 days");

    let policy = RetentionPolicy {
        keep_daily: Some(KeepCount::Count(7)),
        keep_within: Some(compound),
        keep_within_hourly: Some(hourly),
        keep_within_weekly: Some(weekly),
        ..RetentionPolicy::empty()
    };
    assert!(
        policy.validate().is_ok(),
        "(b) RetentionPolicy::validate accepts typed ResticDuration"
    );
    assert!(
        RetentionPolicy::empty().validate().is_err(),
        "(b) RetentionPolicy::validate rejects empty policy"
    );
    assert_eq!(
        policy.reach(),
        Some(RetentionReach::Days(545)),
        "(b) reach uses ResticDuration::as_days"
    );
    assert_eq!(
        policy.to_forget_args(),
        vec![
            "--keep-daily",
            "7",
            "--keep-within",
            "1y6m",
            "--keep-within-hourly",
            "36h",
            "--keep-within-weekly",
            "14d",
        ],
        "(b) to_forget_args emits canonical strings"
    );
    let json_str = serde_json::to_string(&policy).expect("serialize RetentionPolicy JSON");
    let json_rt: RetentionPolicy = serde_json::from_str(&json_str).expect("deserialize JSON");
    assert_eq!(json_rt, policy, "(b) JSON round-trip");
    let toml_str = toml::to_string(&policy).expect("serialize RetentionPolicy TOML");
    let toml_rt: RetentionPolicy = toml::from_str(&toml_str).expect("deserialize TOML");
    assert_eq!(toml_rt, policy, "(b) TOML round-trip");

    let form = RetentionForm::from_policy(&policy);
    assert_eq!(
        (form.keep_within_weekly.num, form.keep_within_weekly.unit),
        (14, DurationUnit::Days),
        "(b) RetentionForm reads single-unit ResticDuration"
    );
    let single_policy = RetentionPolicy {
        keep_within_weekly: Some(weekly),
        ..RetentionPolicy::empty()
    };
    let form_state = RetentionForm::from_policy(&single_policy).state(&single_policy);
    assert_eq!(
        serde_json::to_value(&form_state).expect("state json")["dirty"],
        false,
        "(b) RetentionForm round-trips single-unit ResticDuration cleanly"
    );

    assert_eq!(
        RetentionRule::KeepWithin.duration_in(&policy),
        Some(compound),
        "(b) RetentionRule::duration_in KeepWithin"
    );
    assert_eq!(
        RetentionRule::KeepWithinHourly.duration_in(&policy),
        Some(hourly),
        "(b) RetentionRule::duration_in KeepWithinHourly"
    );
    assert_eq!(
        RetentionRule::KeepWithinWeekly.duration_in(&policy),
        Some(weekly),
        "(b) RetentionRule::duration_in KeepWithinWeekly"
    );
    assert_eq!(
        RetentionRule::KeepDaily.duration_in(&policy),
        None,
        "(b) count rule has no duration"
    );
}

/// AC-M7-528-4 (a), (b): `ExcludeMatchSource` wire strings + `evaluate_exclude_path`, and
/// `SecretKind` + typed `InMemorySecretStore`/`FileSecretStore` round-trips.
#[test]
fn ac_m7_528_4_a_b_exclude_match_source_and_secret_kind() {
    // (a) ExcludeMatchSource serializes as exact snake_case wire strings and evaluate_exclude_path returns each.
    for (variant, wire) in [
        (ExcludeMatchSource::Empty, "\"empty\""),
        (ExcludeMatchSource::None, "\"none\""),
        (ExcludeMatchSource::Folder, "\"folder\""),
        (ExcludeMatchSource::Trash, "\"trash\""),
        (ExcludeMatchSource::Expert, "\"expert\""),
    ] {
        assert_eq!(
            serde_json::to_string(&variant).expect("serialize ExcludeMatchSource"),
            wire,
            "(a) ExcludeMatchSource wire format"
        );
        let back: ExcludeMatchSource =
            serde_json::from_str(wire).expect("deserialize ExcludeMatchSource");
        assert_eq!(back, variant);
    }
    let home = Path::new("/home/alice");
    let rules = ExcludeRules {
        folders: vec!["/home/alice/Downloads".to_string()],
        lines: vec!["*.tmp".to_string()],
        exclude_trash: true,
        ..ExcludeRules::default()
    };
    assert_eq!(
        evaluate_exclude_path(&rules, home, Some(home), "  ").matched_source,
        ExcludeMatchSource::Empty,
        "(a) empty path"
    );
    assert_eq!(
        evaluate_exclude_path(&rules, home, Some(home), "docs/readme.md").matched_source,
        ExcludeMatchSource::None,
        "(a) unmatched path"
    );
    assert_eq!(
        evaluate_exclude_path(&rules, home, Some(home), "/home/alice/Downloads/a.zip")
            .matched_source,
        ExcludeMatchSource::Folder,
        "(a) folder match"
    );
    assert_eq!(
        evaluate_exclude_path(&rules, home, Some(home), ".local/share/Trash/files/x")
            .matched_source,
        ExcludeMatchSource::Trash,
        "(a) trash match"
    );
    assert_eq!(
        evaluate_exclude_path(&rules, home, Some(home), "notes/draft.tmp").matched_source,
        ExcludeMatchSource::Expert,
        "(a) expert rule match"
    );

    // (b) SecretKind parses fixed and generic env kinds, rejects invalid names, and typed stores round-trip.
    assert_eq!(SecretKind::parse("repo").expect("repo"), SecretKind::Repo);
    assert_eq!(SecretKind::parse("rest").expect("rest"), SecretKind::Rest);
    assert_eq!(
        SecretKind::parse("s3_access_key").expect("s3_access_key"),
        SecretKind::S3AccessKey
    );
    assert_eq!(
        SecretKind::parse("s3_secret_key").expect("s3_secret_key"),
        SecretKind::S3SecretKey
    );
    let generic = SecretKind::generic_env("B2_ACCOUNT_KEY").expect("valid generic env");
    assert_eq!(generic.key_name(), "env_B2_ACCOUNT_KEY");
    assert_eq!(
        SecretKind::parse("env_B2_ACCOUNT_KEY").expect("parse env"),
        generic
    );
    assert!(
        SecretKind::parse("env_RESTIC_PASSWORD").is_err(),
        "(b) reserved var rejected"
    );
    assert!(
        SecretKind::parse("unknown_kind").is_err(),
        "(b) unknown kind rejected"
    );

    let dest_id = DestinationId::parse("destaaaa").expect("dest id");
    let secret_val = SecretValue::from_str_secret("secret-payload");
    let mem_store = InMemorySecretStore::new();
    mem_store
        .set_secret(&dest_id, &generic, &secret_val)
        .expect("mem set");
    assert_eq!(
        mem_store.get_secret(&dest_id, &generic).expect("mem get"),
        Some(secret_val.clone()),
        "(b) InMemorySecretStore typed round-trip"
    );
    mem_store
        .delete_secret(&dest_id, &generic)
        .expect("mem delete");
    assert_eq!(
        mem_store
            .get_secret(&dest_id, &generic)
            .expect("mem after delete"),
        None,
        "(b) InMemorySecretStore delete"
    );

    let tmp = TempDir::new().expect("tempdir");
    let file_store = FileSecretStore::new(tmp.path().join("secrets.hex"));
    file_store
        .set_secret(&dest_id, &SecretKind::Repo, &secret_val)
        .expect("file set");
    assert_eq!(
        file_store
            .get_secret(&dest_id, &SecretKind::Repo)
            .expect("file get"),
        Some(secret_val),
        "(b) FileSecretStore typed round-trip"
    );
    file_store
        .delete_secret(&dest_id, &SecretKind::Repo)
        .expect("file delete");
    assert_eq!(
        file_store
            .get_secret(&dest_id, &SecretKind::Repo)
            .expect("file after delete"),
        None,
        "(b) FileSecretStore delete"
    );
}

/// AC-M7-528-4 (c), (d): `OfferToken` (generate, parse, serde, `Borrow<str>`) and legacy
/// `MaintenanceSchedule` cleanup (`prune_interval_days` / `check_interval_days` load & omit).
#[test]
fn ac_m7_528_4_c_d_offer_token_and_legacy_maintenance_cleanup() {
    // (c) Dedicated OfferToken VO: generate, parse, serde, Borrow<str>.
    let token = OfferToken::generate().expect("generate OfferToken");
    assert_eq!(token.as_str().len(), 8, "(c) 8-char Base32 OfferToken");
    assert_eq!(
        OfferToken::parse(token.as_str()).expect("parse generated"),
        token
    );
    let token_json = serde_json::to_string(&token).expect("serialize OfferToken");
    let token_rt: OfferToken = serde_json::from_str(&token_json).expect("deserialize OfferToken");
    assert_eq!(token_rt, token, "(c) OfferToken serde round-trip");
    assert!(
        OfferToken::parse("tok").is_err(),
        "(c) invalid OfferToken rejected"
    );
    let mut offers: HashMap<OfferToken, u32> = HashMap::new();
    let token_str = token.as_str().to_string();
    offers.insert(token, 42);
    assert_eq!(
        offers.get(token_str.as_str()),
        Some(&42),
        "(c) OfferToken supports Borrow<str> lookup"
    );

    // (d) Legacy MaintenanceSchedule with prune_interval_days / check_interval_days still loads
    // in JSON and TOML and omits those legacy keys on re-serialize.
    let legacy_json: MaintenanceSchedule = serde_json::from_str(
        r#"{"prune":{"kind":"manual_only"},"check":{"kind":"manual_only"},"prune_interval_days":7,"check_interval_days":30}"#,
    )
    .expect("(d) legacy MaintenanceSchedule JSON loads");
    let reserialized_json =
        serde_json::to_value(&legacy_json).expect("serialize MaintenanceSchedule JSON");
    assert!(
        reserialized_json.get("prune_interval_days").is_none()
            && reserialized_json.get("check_interval_days").is_none(),
        "(d) legacy interval_days fields must not be re-emitted in JSON"
    );

    let legacy_toml: MaintenanceSchedule = toml::from_str(
        "prune_interval_days = 7\ncheck_interval_days = 30\n\n[prune]\nkind = \"manual_only\"\n\n[check]\nkind = \"manual_only\"\n",
    )
    .expect("(d) legacy MaintenanceSchedule TOML loads");
    let reserialized_toml =
        toml::to_string(&legacy_toml).expect("serialize MaintenanceSchedule TOML");
    assert!(
        !reserialized_toml.contains("prune_interval_days")
            && !reserialized_toml.contains("check_interval_days"),
        "(d) legacy interval_days fields must not be re-emitted in TOML:\n{reserialized_toml}"
    );
}

/// AC-M7-528-5 (c): Module relocation (`Source` in `core/src/backup/source.rs`,
/// `Schedule`/`RunConditions` in `core/src/schedule/types.rs`).
#[test]
fn ac_m7_528_5_c_module_placement() {
    let root = workspace_root();

    // (c) Source/SourceKind/SourceIdentity relocated out of excludes.rs to backup/source.rs;
    // Schedule/TimeOfDay/Weekday/NthWeekday/RunConditions relocated out of retention/policy.rs
    // to schedule/types.rs.
    let backup_source =
        fs::read_to_string(root.join("core/src/backup/source.rs")).expect("read backup/source.rs");
    for sym in [
        "pub struct Source",
        "pub enum SourceKind",
        "pub enum SourceIdentity",
    ] {
        assert!(
            backup_source.contains(sym),
            "(c) core/src/backup/source.rs must define `{sym}`"
        );
    }
    let mut excludes_files = vec![root.join("core/src/excludes.rs")];
    for entry in fs::read_dir(root.join("core/src/excludes")).expect("read core/src/excludes") {
        let path = entry.expect("entry").path();
        if path.extension().is_some_and(|ext| ext == "rs")
            && path.file_name().and_then(|n| n.to_str()) != Some("tests.rs")
        {
            excludes_files.push(path);
        }
    }
    assert!(
        excludes_files.len() >= 8,
        "expected excludes.rs plus >= 7 submodules, got {}",
        excludes_files.len()
    );
    for file in excludes_files {
        let excludes_src = fs::read_to_string(&file).expect("read excludes");
        assert!(
            !excludes_src.contains("pub struct Source {")
                && !excludes_src.contains("pub enum SourceKind {")
                && !excludes_src.contains("pub enum SourceIdentity {"),
            "(c) Source/SourceKind/SourceIdentity must no longer live in {}",
            file.display()
        );
    }

    let retention_policy =
        fs::read_to_string(root.join("core/src/retention/policy.rs")).expect("read policy");
    assert!(
        !retention_policy.contains("pub enum Schedule")
            && !retention_policy.contains("pub struct RunConditions"),
        "(c) Schedule and RunConditions must no longer live in core/src/retention/policy.rs"
    );
    let schedule_types =
        fs::read_to_string(root.join("core/src/schedule/types.rs")).expect("read schedule types");
    for sym in [
        "pub enum Schedule",
        "pub struct TimeOfDay",
        "pub enum Weekday",
        "pub enum NthWeekday",
        "pub struct RunConditions",
    ] {
        assert!(
            schedule_types.contains(sym),
            "(c) core/src/schedule/types.rs must define `{sym}`"
        );
    }
}
