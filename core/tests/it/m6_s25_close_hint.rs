// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S25: `history.db` keeps whether the hint on the first close of the window was shown
//! (`AC-M6-25-1` (b)).

use kestic_core::migrations::{history_migrations, run_migrations};
use kestic_core::run::history::{PauseState, RunHistory};
use rusqlite::Connection;
use time::macros::datetime;

/// AC-M6-25-1 (b): the hint is not shown in a new database, is kept once noted, also when the
/// database is opened again, and other rows of `app_state` do not reset it.
#[test]
fn ac_m6_25_1_b_close_hint_flag_is_kept() {
    let dir = tempfile::tempdir().expect("tempdir");
    let history = RunHistory::open(dir.path()).expect("history");
    assert!(
        !history.close_hint_shown().expect("read"),
        "(b) a new database has not shown the hint"
    );
    history.set_close_hint_shown().expect("note");
    assert!(
        history.close_hint_shown().expect("read"),
        "(b) the hint counts as shown"
    );
    history
        .set_global_pause(Some(&PauseState {
            paused_since: datetime!(2026-12-01 10:00 UTC),
            paused_until: None,
        }))
        .expect("pause");
    history.set_global_pause(None).expect("resume");
    drop(history);
    let again = RunHistory::open(dir.path()).expect("reopen");
    assert!(
        again.close_hint_shown().expect("read"),
        "(b) the flag survives a pause, a resume and a restart"
    );
}

/// AC-M6-25-1 (b): the flag does not reset the global pause kept in the same row.
#[test]
fn ac_m6_25_1_b_close_hint_flag_keeps_the_pause() {
    let dir = tempfile::tempdir().expect("tempdir");
    let history = RunHistory::open(dir.path()).expect("history");
    let pause = PauseState {
        paused_since: datetime!(2026-12-01 10:00 UTC),
        paused_until: Some(datetime!(2026-12-01 11:00 UTC)),
    };
    history.set_global_pause(Some(&pause)).expect("pause");
    history.set_close_hint_shown().expect("note");
    assert_eq!(
        history.get_global_pause().expect("read"),
        Some(pause),
        "the pause stays"
    );
}

/// AC-M6-25-1 (b): a database from before the flag (schema version 6, a paused state) is
/// migrated: the column is added, the pause stays and the hint counts as not shown.
#[test]
fn ac_m6_25_1_b_old_database_gets_the_column() {
    let dir = tempfile::tempdir().expect("tempdir");
    {
        let mut conn = Connection::open(dir.path().join("history.db")).expect("open");
        run_migrations(&mut conn, &history_migrations()[..6]).expect("old schema");
        conn.execute(
            "INSERT INTO app_state (id, global_paused_since_unix) VALUES (1, 1234)",
            [],
        )
        .expect("old row");
    }
    let history = RunHistory::open(dir.path()).expect("migrate");
    let conn = Connection::open(dir.path().join("history.db")).expect("open");
    let columns: Vec<String> = conn
        .prepare("PRAGMA table_info(app_state)")
        .expect("pragma")
        .query_map([], |r| r.get(1))
        .expect("rows")
        .map(|c| c.expect("name"))
        .collect();
    assert!(
        columns.contains(&"close_hint_shown".to_string()),
        "column added: {columns:?}"
    );
    assert!(
        !history.close_hint_shown().expect("read"),
        "an old database has not shown the hint"
    );
    assert_eq!(
        history
            .get_global_pause()
            .expect("read")
            .map(|p| p.paused_since.unix_timestamp()),
        Some(1234),
        "the pause stays"
    );
}
