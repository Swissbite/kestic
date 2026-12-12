// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use kestic_core::clock::{Clock, FakeClock};
use kestic_core::model::{
    Backup, CommandRecord, Destination, DestinationKind, Run, RunStats, RunStatus, SnapshotId,
    Source,
};
use kestic_core::run::history::RunHistory;
use kestic_test_support::password::{assert_no_secret, strong_password};
use std::fs;
use std::time::Duration;
use tempfile::TempDir;
use time::macros::datetime;

#[test]
fn ac_m1_08_1_08_2_08_3_sqlite_history_redacted_logs_and_commands() {
    let dir = TempDir::new().expect("tempdir");
    let state_dir = dir.path().join("state");
    let clock = FakeClock::new(datetime!(2026-12-01 09:00:00 UTC));

    let dest = Destination::new(
        "REST",
        DestinationKind::Rest {
            url: "https://example.invalid/repo".to_string(),
            username: Some("alice".to_string()),
        },
    )
    .expect("dest");
    let backup = Backup::new("Home", Source::folder("/home/alice"), dest.id.clone()).expect("bk");

    let mut run = Run::new_backup(&clock, &backup).expect("run");
    let repo_pw_text = strong_password();
    let rest_pw_text = strong_password();
    let (repo_pw, rest_pw) = (repo_pw_text.as_str(), rest_pw_text.as_str());

    clock.advance(Duration::from_secs(42));
    run.finish_ok(&clock, Some(0)).expect("finish ok");
    run.set_summary_message(Some(format!("Done without leaking {repo_pw}")));
    run.set_backup_stats(RunStats {
        files_new: 5,
        total_files_processed: 10,
        snapshot_id: Some(SnapshotId::parse("a1b2c3d4").expect("valid snapshot id")),
        ..RunStats::default()
    })
    .expect("backup stats");
    run.push_command(CommandRecord {
        executable: "/usr/bin/restic".to_string(),
        args: vec![
            "-r".to_string(),
            dest.kind.repository_uri(),
            "backup".to_string(),
            "/home/alice".to_string(),
        ],
        env_keys: vec![
            "RESTIC_PASSWORD_COMMAND".to_string(),
            "RESTIC_REST_USERNAME".to_string(),
            "RESTIC_REST_PASSWORD".to_string(),
        ],
        started_at: datetime!(2026-12-01 09:00:00 UTC),
        duration_ms: 42_000,
        exit_code: 0,
    });

    {
        let mut history = RunHistory::open(&state_dir).expect("open history");
        let log_path = history
            .write_redacted_log(
                run.id(),
                &[
                    format!("debug using {repo_pw} and {rest_pw}"),
                    "snapshot a1b2c3d4 saved".to_string(),
                ],
                &[repo_pw, rest_pw],
            )
            .expect("write log");
        run.set_log_path(Some(log_path));
        history
            .upsert_run(&run, &[repo_pw, rest_pw])
            .expect("upsert run");
    }

    // Reopen SQLite after simulated daemon restart (`AC-M1-08-1`).
    let reopened = RunHistory::open(&state_dir).expect("reopen history");
    let runs = reopened.list_runs().expect("list runs");
    assert_eq!(runs.len(), 1);
    let loaded = &runs[0];
    assert_eq!(loaded.id(), run.id());
    assert_eq!(loaded.status(), RunStatus::Ok);
    assert_eq!(loaded.exit_code(), Some(0));
    assert_eq!(loaded.duration_ms(), Some(42_000));
    assert_eq!(loaded.commands().len(), 1);
    assert_eq!(loaded.commands()[0].executable, "/usr/bin/restic");
    assert_eq!(loaded.commands()[0].exit_code, 0);
    assert_eq!(loaded.commands()[0].duration_ms, 42_000);

    // AC-M1-08-2: Zero secret leaks in summary or log file.
    assert_no_secret(
        loaded.summary_message().expect("summary"),
        repo_pw,
        "loaded summary (repo password)",
    );
    let log_text = fs::read_to_string(loaded.log_path().expect("log path")).expect("read log file");
    assert_no_secret(&log_text, repo_pw, "log file (repo password)");
    assert_no_secret(&log_text, rest_pw, "log file (REST password)");
    // The SQLite file itself (and its write-ahead log) holds neither secret.
    let mut sqlite_bytes = fs::read(state_dir.join("history.db")).expect("read history.db");
    if let Ok(wal) = fs::read(state_dir.join("history.db-wal")) {
        sqlite_bytes.extend(wal);
    }
    let sqlite_text = String::from_utf8_lossy(&sqlite_bytes);
    assert_no_secret(&sqlite_text, repo_pw, "history.db (repo password)");
    assert_no_secret(&sqlite_text, rest_pw, "history.db (REST password)");
    assert!(log_text.contains("***REDACTED***"));
    assert!(log_text.contains("snapshot a1b2c3d4 saved"));
}

#[test]
fn ac_m1_08_4_log_retention_deletes_only_logs_older_than_90_days_and_outside_last_100() {
    let dir = TempDir::new().expect("tempdir");
    let state_dir = dir.path().join("state");
    let clock = FakeClock::new(datetime!(2026-12-31 12:00:00 UTC));

    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: "/tmp/repo".into(),
        },
    )
    .expect("dest");
    let backup = Backup::new("Home", Source::folder("/home/alice"), dest.id).expect("bk");

    let mut history = RunHistory::open(&state_dir).expect("open");

    // Create 120 runs:
    // - 30 runs older than 90 days (e.g., 120..=91 days before 2026-12-31)
    // - 90 runs younger than 90 days (e.g., 89..=0 days before 2026-12-31)
    // Newest 100 runs = 90 younger + 10 newest of the 30 old runs.
    // Remaining 20 oldest runs are BOTH > 90 days old AND outside newest 100 -> deleted!
    let now = clock.now_utc();
    let mut created_ids = Vec::new();
    for age_days in (1..=30).map(|i| 90 + i) {
        let ts = now - time::Duration::days(age_days);
        clock.set(ts);
        let mut run = Run::new_backup(&clock, &backup).expect("old run");
        run.finish_ok(&clock, Some(0)).expect("finish ok");
        let log_path = history
            .write_redacted_log(run.id(), &[format!("log age {age_days}d")], &[])
            .expect("log");
        run.set_log_path(Some(log_path));
        history.upsert_run(&run, &[]).expect("upsert");
        created_ids.push((age_days, run.id().clone()));
    }
    for age_days in 0..90 {
        let ts = now - time::Duration::days(age_days);
        clock.set(ts);
        let mut run = Run::new_backup(&clock, &backup).expect("recent run");
        run.finish_ok(&clock, Some(0)).expect("finish ok");
        let log_path = history
            .write_redacted_log(run.id(), &[format!("log age {age_days}d")], &[])
            .expect("log");
        run.set_log_path(Some(log_path));
        history.upsert_run(&run, &[]).expect("upsert");
        created_ids.push((age_days, run.id().clone()));
    }

    clock.set(now);
    let deleted = history
        .prune_logs_for_backup(&backup.id, &clock)
        .expect("prune");
    assert_eq!(deleted, 20, "expected exactly 20 old logs deleted");

    let remaining_files = fs::read_dir(state_dir.join("logs"))
        .expect("read logs dir")
        .count();
    assert_eq!(remaining_files, 100, "expected exactly 100 logs retained");
}

#[test]
fn ac_m1_10_2_running_runs_become_interrupted_on_startup() {
    let dir = TempDir::new().expect("tempdir");
    let state_dir = dir.path().join("state");
    let clock = FakeClock::new(datetime!(2026-12-01 08:00:00 UTC));

    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: "/tmp/repo".into(),
        },
    )
    .expect("dest");
    let backup = Backup::new("Home", Source::folder("/home/alice"), dest.id).expect("bk");

    let run = Run::new_backup(&clock, &backup).expect("running run");
    assert_eq!(run.status(), RunStatus::Running);

    {
        let mut history = RunHistory::open(&state_dir).expect("open");
        history.upsert_run(&run, &[]).expect("save running");
    }

    clock.advance(Duration::from_secs(300));
    let history = RunHistory::open(&state_dir).expect("reopen");
    let updated = history
        .mark_interrupted_on_startup(&clock)
        .expect("mark interrupted");
    assert_eq!(updated, 1);

    let loaded = history.get_run(run.id()).expect("get").expect("exists");
    assert_eq!(loaded.status(), RunStatus::Interrupted);
    assert_eq!(loaded.interruption_reason(), None);
    assert_eq!(
        loaded.finished_at(),
        Some(datetime!(2026-12-01 08:05:00 UTC))
    );
}

/// Issue #482: `interruption_reason` round-trips through SQLite for `Sleep`, `Stop`, and `None`.
#[test]
fn issue_482_interruption_reason_persists_in_history() {
    use kestic_i18n::codes::InterruptionReason;

    let dir = TempDir::new().expect("tempdir");
    let state_dir = dir.path().join("state");
    let clock = FakeClock::new(datetime!(2026-12-01 08:00:00 UTC));

    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: "/tmp/repo".into(),
        },
    )
    .expect("dest");
    let backup = Backup::new("Home", Source::folder("/home/alice"), dest.id).expect("bk");

    let mut history = RunHistory::open(&state_dir).expect("open");
    let mut ids = Vec::new();
    for reason in [
        Some(InterruptionReason::Stop),
        Some(InterruptionReason::Sleep),
        None,
    ] {
        let mut run = Run::new_backup(&clock, &backup).expect("run");
        run.finish_interrupted(&clock, None, reason)
            .expect("finish interrupted");
        history.upsert_run(&run, &[]).expect("upsert");
        ids.push((run.id().clone(), reason));
        clock.advance(Duration::from_secs(60));
    }
    drop(history);

    let reopened = RunHistory::open(&state_dir).expect("reopen");
    for (id, expected) in &ids {
        let loaded = reopened.get_run(id).expect("get").expect("run exists");
        assert_eq!(
            loaded.interruption_reason(),
            *expected,
            "get_run {expected:?}"
        );
    }
    let listed = reopened.list_runs().expect("list_runs");
    for (id, expected) in &ids {
        let found = listed.iter().find(|r| r.id() == id).expect("listed");
        assert_eq!(
            found.interruption_reason(),
            *expected,
            "list_runs {expected:?}"
        );
    }
}

/// Issue #482: `mark_interrupted_on_shutdown` records `InterruptionReason::Stop` on unfinished
/// runs (running backups and pending restores).
#[test]
fn issue_482_mark_interrupted_on_shutdown_sets_stop_reason() {
    use kestic_i18n::codes::InterruptionReason;

    let dir = TempDir::new().expect("tempdir");
    let state_dir = dir.path().join("state");
    let clock = FakeClock::new(datetime!(2026-12-01 08:00:00 UTC));

    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: "/tmp/repo".into(),
        },
    )
    .expect("dest");
    let backup = Backup::new("Home", Source::folder("/home/alice"), dest.id.clone()).expect("bk");

    let running = Run::new_backup(&clock, &backup).expect("running");
    let pending_restore = Run::new_pending_restore(
        &clock,
        dest.id,
        None,
        kestic_core::model::PendingReason::Queued,
    )
    .expect("restore");

    let mut history = RunHistory::open(&state_dir).expect("open");
    history.upsert_run(&running, &[]).expect("save running");
    history
        .upsert_run(&pending_restore, &[])
        .expect("save pending restore");

    clock.advance(Duration::from_secs(30));
    let changed = history
        .mark_interrupted_on_shutdown(&clock, "Interrupted because Kestic was stopped")
        .expect("mark shutdown");
    assert_eq!(changed, 2);

    for id in [running.id(), pending_restore.id()] {
        let loaded = history.get_run(id).expect("get").expect("exists");
        assert_eq!(loaded.status(), RunStatus::Interrupted);
        assert_eq!(loaded.interruption_reason(), Some(InterruptionReason::Stop));
        assert_eq!(
            loaded.summary_message(),
            Some("Interrupted because Kestic was stopped")
        );
    }
}

/// Issue #482: migrating a v9 database to v10 preserves pre-existing interrupted runs with
/// `interruption_reason == None`, unknown DB strings are rejected on read, and `Run` JSON
/// without `interruption_reason` deserializes as `None`.
#[test]
fn issue_482_v9_migration_and_unknown_interruption_reason() {
    use kestic_core::migrations::{history_migrations, run_migrations};

    let dir = TempDir::new().expect("tempdir");
    let state_dir = dir.path().join("state");
    std::fs::create_dir_all(&state_dir).expect("mkdir state");
    let db_path = state_dir.join("history.db");

    {
        let mut conn = rusqlite::Connection::open(&db_path).expect("open v9 db");
        run_migrations(&mut conn, &history_migrations()[..9]).expect("migrate to v9");
        conn.execute(
            "INSERT INTO runs (id, kind, backup_id, destination_id, status, started_at_unix, started_at, summary_message)
             VALUES ('aaaaaaaa', 'backup', 'bbbbbbbb', 'cccccccc', 'interrupted', 1700000000, '2023-11-14T22:13:20Z', 'Interrupted by system sleep')",
            [],
        )
        .expect("seed v9 row");
    }

    let history = RunHistory::open(&state_dir).expect("open migrates v9 -> v10");
    let run_id = kestic_core::model::RunId::parse("aaaaaaaa").expect("run id");
    let loaded = history
        .get_run(&run_id)
        .expect("get")
        .expect("v9 row exists");
    assert_eq!(loaded.status(), RunStatus::Interrupted);
    assert_eq!(loaded.interruption_reason(), None);

    // JSON without `interruption_reason` deserializes cleanly as `None`.
    let mut json = serde_json::to_value(&loaded).expect("to_value");
    json.as_object_mut()
        .expect("object")
        .remove("interruption_reason");
    let decoded: Run = serde_json::from_value(json).expect("deserialize without field");
    assert_eq!(decoded.interruption_reason(), None);

    // Corrupt / unknown DB value in `interruption_reason` is rejected on read.
    let conn = rusqlite::Connection::open(&db_path).expect("reopen db");
    conn.execute(
        "UPDATE runs SET interruption_reason = 'cosmic_ray' WHERE id = 'aaaaaaaa'",
        [],
    )
    .expect("write unknown interruption_reason");
    assert!(
        history.get_run(&run_id).is_err(),
        "unknown interruption_reason in SQLite must fail deserialization"
    );
}
