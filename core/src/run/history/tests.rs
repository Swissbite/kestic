// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[test]
fn stored_integer_outside_the_target_range_is_a_corrupted_row() {
    let dir = tempfile::tempdir().expect("tempdir");
    let history = RunHistory::open(dir.path()).expect("open history");
    let backup_id = BackupId::generate().expect("backup id");
    history
        .conn
        .execute(
            "INSERT INTO backup_state (backup_id, backoff_attempt) VALUES (?1, -1)",
            params![backup_id.as_str()],
        )
        .expect("insert corrupted row");

    let err = history
        .get_backup_runtime_state(&backup_id)
        .expect_err("a negative retry count must not load");
    assert!(
        matches!(
            err,
            HistoryError::Sqlite(rusqlite::Error::IntegralValueOutOfRange(4, -1))
        ),
        "unexpected error: {err:?}"
    );
}

#[test]
fn value_beyond_the_sqlite_integer_range_is_not_written() {
    assert_eq!(
        to_sql_int(u64::from(u32::MAX)).ok(),
        Some(i64::from(u32::MAX))
    );
    let err = to_sql_int(u64::MAX).expect_err("u64::MAX does not fit into i64");
    assert!(
        matches!(err, rusqlite::Error::ToSqlConversionFailure(_)),
        "unexpected error: {err:?}"
    );
}

#[test]
fn run_error_kind_round_trips_through_sqlite() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut history = RunHistory::open(dir.path()).expect("open history");
    let clock = crate::clock::FakeClock::new(time::macros::datetime!(2026-12-01 10:00:00 UTC));
    let dest = DestinationId::generate().expect("dest id");
    let mut run = Run::new_maintenance(&clock, dest).expect("run");
    run.finish_error(
        &clock,
        Some(12),
        Some(kestic_i18n::codes::ErrorKind::WrongPassword),
    )
    .expect("finish error");
    history.upsert_run(&run, &[]).expect("upsert run");

    let loaded = history.get_run(run.id()).expect("get run").expect("exists");
    assert_eq!(
        loaded.error_kind(),
        Some(kestic_i18n::codes::ErrorKind::WrongPassword)
    );
    let listed = history.list_runs().expect("list runs");
    assert_eq!(listed.len(), 1);
    assert_eq!(
        listed[0].error_kind(),
        Some(kestic_i18n::codes::ErrorKind::WrongPassword)
    );
}

/// AC-M9-478-2 (b), (c): `recovery_kit_tested_at` and `recovery_kit_tested_key_id` round-trip
/// through SQLite and `tested_at_for_kit` exposes the timestamp only on an exact non-empty
/// key ID match.
#[test]
fn ac_m9_478_2_tested_at_round_trips_and_matches_active_kit_id() {
    let dir = tempfile::tempdir().expect("tempdir");
    let history = RunHistory::open(dir.path()).expect("open history");
    let dest = DestinationId::generate().expect("dest id");
    let k1 = "1111111111111111111111111111111111111111111111111111111111111111";
    let k2 = "2222222222222222222222222222222222222222222222222222222222222222";
    let ts = time::macros::datetime!(2026-12-10 08:30:00 UTC);

    let state = DestinationMaintenanceState {
        recovery_kit_tested_at: Some(ts),
        recovery_kit_tested_key_id: Some(k1.to_string()),
        ..DestinationMaintenanceState::default()
    };
    history
        .upsert_destination_maintenance_state(&dest, &state)
        .expect("upsert");

    let loaded = history
        .get_destination_maintenance_state(&dest)
        .expect("get");
    assert_eq!(loaded.recovery_kit_tested_at, Some(ts));
    assert_eq!(loaded.recovery_kit_tested_key_id.as_deref(), Some(k1));
    assert_eq!(loaded.tested_at_for_kit(Some(k1)), Some(ts));
    assert_eq!(loaded.tested_at_for_kit(Some(k2)), None);
    assert_eq!(loaded.tested_at_for_kit(None), None);
    assert_eq!(loaded.tested_at_for_kit(Some("")), None);

    let empty_key = DestinationMaintenanceState {
        recovery_kit_tested_at: Some(ts),
        recovery_kit_tested_key_id: Some(String::new()),
        ..DestinationMaintenanceState::default()
    };
    assert_eq!(empty_key.tested_at_for_kit(None), None);
    assert_eq!(empty_key.tested_at_for_kit(Some("")), None);

    let null_key = DestinationMaintenanceState {
        recovery_kit_tested_at: Some(ts),
        recovery_kit_tested_key_id: None,
        ..DestinationMaintenanceState::default()
    };
    assert_eq!(null_key.tested_at_for_kit(None), None);
}
