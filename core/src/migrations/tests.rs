// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[test]
fn history_migrations_are_valid_and_idempotent() {
    validate_migrations(history_migrations()).expect("valid migration sequence");
    let mut conn = Connection::open_in_memory().expect("open memory db");
    assert_eq!(current_schema_version(&conn).unwrap(), 0);

    run_migrations(&mut conn, history_migrations()).expect("migrate empty db");
    assert_eq!(
        current_schema_version(&conn).unwrap(),
        history_migrations().last().unwrap().version
    );

    // Re-running is a no-op.
    run_migrations(&mut conn, history_migrations()).expect("idempotent rerun");
    assert_eq!(
        current_schema_version(&conn).unwrap(),
        history_migrations().last().unwrap().version
    );
}

#[test]
fn upgrades_legacy_unversioned_m2_database_preserving_data() {
    let mut conn = Connection::open_in_memory().expect("open memory db");
    conn.execute_batch(
        "CREATE TABLE runs (
            id TEXT PRIMARY KEY NOT NULL,
            kind TEXT NOT NULL,
            backup_id TEXT,
            destination_id TEXT NOT NULL,
            status TEXT NOT NULL,
            started_at_unix INTEGER NOT NULL,
            started_at TEXT NOT NULL,
            finished_at TEXT,
            duration_ms INTEGER,
            exit_code INTEGER,
            summary_message TEXT,
            stats_json TEXT,
            log_path TEXT
        );
        CREATE TABLE backup_state (
            backup_id TEXT PRIMARY KEY NOT NULL,
            pending_forget INTEGER NOT NULL DEFAULT 0
        );
        INSERT INTO runs (id, kind, backup_id, destination_id, status, started_at_unix, started_at)
        VALUES ('r1', 'backup', 'b1', 'd1', 'ok', 1700000000, '2023-11-14T22:13:20Z');
        INSERT INTO backup_state (backup_id, pending_forget) VALUES ('b1', 1);",
    )
    .expect("seed legacy M2 schema");
    assert_eq!(current_schema_version(&conn).unwrap(), 0);

    run_migrations(&mut conn, history_migrations()).expect("upgrade M2 -> current");
    assert_eq!(
        current_schema_version(&conn).unwrap(),
        history_migrations().last().unwrap().version
    );

    let (pending_reason, error_kind, interruption_reason): (
        Option<String>,
        Option<String>,
        Option<String>,
    ) = conn
        .query_row(
            "SELECT pending_reason, error_kind, interruption_reason FROM runs WHERE id = 'r1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .expect("pending_reason, error_kind, and interruption_reason columns exist");
    assert!(pending_reason.is_none());
    assert!(error_kind.is_none());
    assert!(interruption_reason.is_none());

    let (pf, backoff, bkind): (i64, i64, Option<String>) = conn
        .query_row(
            "SELECT pending_forget, backoff_attempt, backoff_kind FROM backup_state WHERE backup_id = 'b1'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .expect("M2 row preserved with M3 default column");
    assert_eq!(pf, 1);
    assert_eq!(backoff, 0);
    assert!(bkind.is_none());
}

#[test]
fn rejects_unsupported_future_schema_version() {
    let mut conn = Connection::open_in_memory().expect("open memory db");
    conn.pragma_update(None, "user_version", 999).unwrap();
    let err = run_migrations(&mut conn, history_migrations()).unwrap_err();
    let latest = history_migrations().last().unwrap().version;
    assert!(matches!(
        err,
        MigrationError::UnsupportedFutureVersion {
            current: 999,
            max_supported
        } if max_supported == latest
    ));
}

/// AC-M9-706-3 (b): migration v11 adds `last_connected_at_unix` and
/// `last_unplugged_reminded_at_unix` to `destination_state`.
#[test]
fn ac_m9_706_3_migration_v11_adds_removable_tracking_columns() {
    let mut conn = Connection::open_in_memory().expect("open memory db");
    run_migrations(&mut conn, &history_migrations()[..11]).expect("migrate to v11");
    assert_eq!(current_schema_version(&conn).unwrap(), 11);

    conn.execute(
        "INSERT INTO destination_state (destination_id, last_connected_at_unix, last_unplugged_reminded_at_unix)
         VALUES ('destaaaa', 1700000100, 1700000200)",
        [],
    )
    .expect("insert v11 columns");
    let (conn_at, rem_at): (Option<i64>, Option<i64>) = conn
        .query_row(
            "SELECT last_connected_at_unix, last_unplugged_reminded_at_unix
             FROM destination_state WHERE destination_id = 'destaaaa'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("query v11 columns");
    assert_eq!(conn_at, Some(1_700_000_100));
    assert_eq!(rem_at, Some(1_700_000_200));
}

/// AC-M9-478-2 (a): migration v12 adds `recovery_kit_tested_at_unix` and
/// `recovery_kit_tested_key_id` to `destination_state` while preserving populated v11 rows.
#[test]
fn ac_m9_478_2_migration_v12_adds_recovery_kit_tested_columns() {
    let mut conn = Connection::open_in_memory().expect("open memory db");
    run_migrations(&mut conn, &history_migrations()[..11]).expect("migrate to v11");
    conn.execute(
        "INSERT INTO destination_state (destination_id, last_prune_at_unix, repo_id, repo_version, last_connected_at_unix)
         VALUES ('destaaaa', 1700000050, 'repoid123', 2, 1700000100)",
        [],
    )
    .expect("seed populated v11 row");

    run_migrations(&mut conn, history_migrations()).expect("upgrade v11 -> v12");
    assert_eq!(current_schema_version(&conn).unwrap(), 12);

    struct MigratedRow {
        prune_at: Option<i64>,
        repo_id: Option<String>,
        repo_ver: Option<i64>,
        conn_at: Option<i64>,
        tested_at: Option<i64>,
        tested_key: Option<String>,
    }
    let MigratedRow {
        prune_at,
        repo_id,
        repo_ver,
        conn_at,
        tested_at,
        tested_key,
    } = conn
        .query_row(
            "SELECT last_prune_at_unix, repo_id, repo_version, last_connected_at_unix,
                    recovery_kit_tested_at_unix, recovery_kit_tested_key_id
             FROM destination_state WHERE destination_id = 'destaaaa'",
            [],
            |r| {
                Ok(MigratedRow {
                    prune_at: r.get(0)?,
                    repo_id: r.get(1)?,
                    repo_ver: r.get(2)?,
                    conn_at: r.get(3)?,
                    tested_at: r.get(4)?,
                    tested_key: r.get(5)?,
                })
            },
        )
        .expect("query migrated row");
    assert_eq!(prune_at, Some(1_700_000_050));
    assert_eq!(repo_id.as_deref(), Some("repoid123"));
    assert_eq!(repo_ver, Some(2));
    assert_eq!(conn_at, Some(1_700_000_100));
    assert_eq!(tested_at, None);
    assert_eq!(tested_key, None);

    conn.execute(
        "UPDATE destination_state
         SET recovery_kit_tested_at_unix = 1700000999, recovery_kit_tested_key_id = ?1
         WHERE destination_id = 'destaaaa'",
        ["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"],
    )
    .expect("update v12 columns");
    let (written_at, written_key): (Option<i64>, Option<String>) = conn
        .query_row(
            "SELECT recovery_kit_tested_at_unix, recovery_kit_tested_key_id
             FROM destination_state WHERE destination_id = 'destaaaa'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("read updated v12 columns");
    assert_eq!(written_at, Some(1_700_000_999));
    assert_eq!(
        written_key.as_deref(),
        Some("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")
    );
}
