// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests of `run_log_texts`: the log view and the clean-up table of the run detail page
//! (M6-S12).

use super::*;
use crate::time_texts::format_time_seconds;
use kestic_core::run::log::timed_line;
use time::OffsetDateTime;
use time::macros::datetime;

fn lines(text: &[&str]) -> Vec<String> {
    text.iter().map(|l| (*l).to_string()).collect()
}

/// When Kestic read line `index` of [`backup_log`]: one second after the line before.
fn read_at(index: i64) -> OffsetDateTime {
    datetime!(2026-11-30 10:15:00 UTC) + time::Duration::seconds(index)
}

/// A backup log with a file line, progress, a read error, the summary, the retention plan and
/// the exit error, each line with the time Kestic read it.
fn backup_log() -> Vec<String> {
    untimed_backup_log()
        .iter()
        .zip(0..)
        .map(|(line, i)| timed_line(read_at(i), line))
        .collect()
}

/// [`backup_log`] as a log written before Kestic recorded the time of each line.
fn untimed_backup_log() -> Vec<String> {
    lines(&[
        r#"{"message_type":"verbose_status","action":"new","item":"/home/u/docs/a.txt"}"#,
        r#"{"message_type":"status","seconds_elapsed":3,"seconds_remaining":2,"percent_done":0.5,"total_files":4,"files_done":2,"total_bytes":2000,"bytes_done":1000}"#,
        r#"{"message_type":"error","error":{"message":"open /home/u/docs/b.txt: permission denied"},"during":"archival","item":"/home/u/docs/b.txt"}"#,
        r#"{"message_type":"summary","files_new":1,"files_changed":2,"files_unmodified":3,"data_added":4096,"total_duration":75.5,"snapshot_id":"1a2b3c4d5e6f7a8b"}"#,
        r#"[{"tags":["kestic:bk_1"],"keep":[{"id":"a"},{"id":"b"}],"remove":[{"id":"c"}],"reasons":[]}]"#,
        "Warning: at least one source file could not be read",
        r#"{"message_type":"exit_error","code":3,"message":"Warning: at least one source file could not be read"}"#,
    ])
}

fn texts(rows: &[LogRowView]) -> Vec<&str> {
    rows.iter().map(|r| r.text.as_str()).collect()
}

/// AC-M6-12-1 (a): every JSON line shows as a sentence of the GUI, without JSON.
#[test]
fn ac_m6_12_1_a_rows_are_readable_sentences() {
    let rows = log_rows(&backup_log());
    assert_eq!(
        texts(&rows),
        vec![
            "New: /home/u/docs/a.txt",
            "Backing up: 50% · 2 of 4 files · 1 KB of 2 KB",
            "open /home/u/docs/b.txt: permission denied",
            "Backup finished: 1 new, 2 changed, 3 unchanged files, 4 KB added · Snapshot 1a2b3c4d",
            "Retention plan: keep 2, remove 1 snapshot",
            "Warning: at least one source file could not be read",
            "restic ended with exit code 3: Warning: at least one source file could not be read",
        ],
        "(a) texts"
    );
    assert!(
        rows.iter()
            .all(|r| !r.text.contains('{') && !r.text.contains("message_type")),
        "(a) no JSON in the shown texts"
    );
    let other = log_rows(&lines(&[
        r#"{"message_type":"summary","seconds_elapsed":2,"total_files":3,"files_restored":3,"total_bytes":15,"bytes_restored":15}"#,
        r#"{"message_type":"summary","num_errors":2}"#,
        r#"{"message_type":"summary","num_errors":0}"#,
        r#"{"message_type":"summary","blobs":{"remove_total":1},"bytes":{"remove_total":2048}}"#,
        r#"{"message_type":"status","seconds_elapsed":1,"percent_done":0.25,"total_files":4,"files_restored":1,"total_bytes":40,"bytes_restored":10}"#,
    ]));
    assert_eq!(
        texts(&other),
        vec![
            "Restore finished: 3 of 3 files, 15 B",
            "Verify finished: 2 errors found",
            "Verify finished: no errors found",
            "Clean up finished: 2 KB freed",
            "Restoring: 25% · 1 of 4 files · 10 B of 40 B",
        ],
        "(a) restore, check and clean-up texts"
    );
}

/// AC-M6-12-1 (b): a message Kestic does not know shows its type and plain values.
#[test]
fn ac_m6_12_1_b_unknown_message_reads_as_values() {
    let rows = log_rows(&lines(&[
        r#"{"message_type":"brand_new","count":3,"nested":{"a":1}}"#,
        r#"{"message_type":"verbose_status","action":"teleported","item":"/a"}"#,
        r#"{"something":"else"}"#,
    ]));
    assert_eq!(
        texts(&rows),
        vec![
            "restic message brand_new: count: 3",
            "teleported: /a",
            "restic output: something: else",
        ],
        "(b) readable fallback"
    );
}

/// AC-M6-12-1 (c): a redacted secret stays redacted in the shown text and in the copied log.
#[test]
fn ac_m6_12_1_c_redacted_secret_stays_redacted() {
    let rows = log_rows(&lines(&[
        r#"{"message_type":"exit_error","code":1,"message":"Fatal: wrong password ***REDACTED***"}"#,
    ]));
    assert!(
        rows[0].text.contains("***REDACTED***"),
        "(c) shown text: {}",
        rows[0].text
    );
    assert!(
        copy_text(&rows).contains("***REDACTED***"),
        "(c) copied text"
    );
}

/// AC-M6-12-2 (a): «Warnings» keeps warnings and errors, «Errors» only errors, by the parsed
/// severity; the search looks at the shown text.
#[test]
fn ac_m6_12_2_a_filter_by_severity_and_shown_text() {
    let rows = log_rows(&backup_log());
    let shown = |filter: LevelFilter, query: &str| -> Vec<&str> {
        rows.iter()
            .filter(|r| row_matches(r, filter, query))
            .map(|r| r.text.as_str())
            .collect()
    };
    assert_eq!(shown(LevelFilter::All, "").len(), rows.len(), "(a) all");
    assert_eq!(
        shown(LevelFilter::Warnings, ""),
        vec![
            "open /home/u/docs/b.txt: permission denied",
            "Warning: at least one source file could not be read",
            "restic ended with exit code 3: Warning: at least one source file could not be read",
        ],
        "(a) warnings and errors"
    );
    assert_eq!(
        shown(LevelFilter::Errors, ""),
        vec!["open /home/u/docs/b.txt: permission denied"],
        "(a) errors"
    );
    assert_eq!(
        shown(LevelFilter::All, "BACKUP FINISHED"),
        vec![
            "Backup finished: 1 new, 2 changed, 3 unchanged files, 4 KB added · Snapshot 1a2b3c4d"
        ],
        "(a) search in the shown text, any case"
    );
    assert_eq!(
        shown(LevelFilter::Errors, "permission"),
        vec!["open /home/u/docs/b.txt: permission denied"],
        "(a) severity and search together"
    );
    assert_eq!(LevelFilter::parse("warnings"), LevelFilter::Warnings);
    assert_eq!(LevelFilter::parse("errors"), LevelFilter::Errors);
    assert_eq!(LevelFilter::parse(""), LevelFilter::All);
}

/// AC-M6-12-2 (b): words that only stand in the raw JSON find nothing.
#[test]
fn ac_m6_12_2_b_raw_json_is_not_searched() {
    let rows = log_rows(&backup_log());
    for query in [
        "message_type",
        "files_new",
        "seconds_elapsed",
        "archival",
        "{",
    ] {
        assert!(
            !rows.iter().any(|r| row_matches(r, LevelFilter::All, query)),
            "(b) «{query}» only in the raw JSON"
        );
    }
}

/// AC-M6-12-3 (a): «Copy Log» copies one readable line per row with time, severity and text;
/// (b) the raw line stays only on the row (for expert mode) and in the log file.
#[test]
fn ac_m6_12_3_a_b_copied_log_is_readable_raw_line_kept() {
    let rows = log_rows(&backup_log());
    let copied = copy_text(&rows);
    let copied_lines: Vec<&str> = copied.lines().collect();
    assert_eq!(copied_lines.len(), rows.len(), "(a) one line per row");
    assert_eq!(
        copied_lines[1],
        format!(
            "{}  Info  Backing up: 50% · 2 of 4 files · 1 KB of 2 KB",
            format_time_seconds(read_at(1))
        ),
        "(a) time, severity, text"
    );
    let untimed = copy_text(&log_rows(&untimed_backup_log()));
    assert_eq!(
        untimed.lines().nth(2),
        Some("–  Error  open /home/u/docs/b.txt: permission denied"),
        "(a) a line of an older log, without time"
    );
    assert!(!copied.contains("message_type"), "(a) no raw JSON copied");
    assert_eq!(
        rows[2].raw,
        untimed_backup_log()[2],
        "(b) the raw line is kept, without its time"
    );
}

/// AC-M6-12-4 (a): the clean-up table of the restic 0.20.0 fixture has its six labelled rows
/// with blobs and size; (c) text output gives no table.
#[test]
fn ac_m6_12_4_clean_up_table_rows() {
    let fixture = include_str!("../../../../core/tests/fixtures/prune_restic_0.20.0.json");
    let rows = prune_rows(&lines(&[fixture.trim()]));
    let cells: Vec<(&str, &str, &str)> = rows
        .iter()
        .map(|r| (r.label.as_str(), r.blobs.as_str(), r.size.as_str()))
        .collect();
    assert_eq!(
        cells,
        vec![
            ("Repacked", "3", "1.0 MB"),
            ("Removed", "2", "400 KB"),
            ("Deleted", "3", "887 B"),
            ("Total freed", "5", "401 KB"),
            ("Remaining", "5", "601 KB"),
            ("Unused after clean up", "–", "0 B"),
        ],
        "(a) rows, blobs and size"
    );
    let text = include_str!("../../../../core/tests/fixtures/prune_restic_0.19.1.txt");
    let text_lines: Vec<String> = text.lines().map(ToOwned::to_owned).collect();
    assert!(prune_rows(&text_lines).is_empty(), "(c) no table from text");
}

/// AC-M6-12-5 (a), (c): each row has the local time Kestic read its line («–» in older logs),
/// a severity word and a level code that QML shows with an icon.
#[test]
fn ac_m6_12_5_rows_have_time_and_severity() {
    let rows = log_rows(&backup_log());
    let cells: Vec<(String, &str, &str)> = rows
        .iter()
        .map(|r| (r.time.clone(), r.level, r.severity.as_str()))
        .collect();
    let at = |i| format_time_seconds(read_at(i));
    assert_eq!(
        cells,
        vec![
            (at(0), "info", "Info"),
            (at(1), "info", "Info"),
            (at(2), "error", "Error"),
            (at(3), "info", "Info"),
            (at(4), "info", "Info"),
            (at(5), "warning", "Warning"),
            (at(6), "warning", "Warning"),
        ],
        "(a), (c) time, level and severity word"
    );
    let shown = format_time_seconds(read_at(2));
    assert_eq!(shown.len(), 8, "(a) the time as HH:MM:SS: {shown}");
    assert!(shown.ends_with(":02"), "(a) with its seconds: {shown}");
    let untimed = log_rows(&untimed_backup_log());
    assert!(
        untimed.iter().all(|r| r.time == "–"),
        "(a) «–» for the lines of an older log"
    );
}

/// AC-M6-12-6 (a): the accessible name of a warning or error row begins with its severity.
#[test]
fn ac_m6_12_6_accessible_name_begins_with_the_severity() {
    let rows = log_rows(&backup_log());
    assert_eq!(
        rows[2].accessible_name(),
        "Error: open /home/u/docs/b.txt: permission denied",
        "(a) error"
    );
    assert_eq!(
        rows[5].accessible_name(),
        "Warning: Warning: at least one source file could not be read",
        "(a) warning"
    );
    assert_eq!(
        rows[0].accessible_name(),
        "New: /home/u/docs/a.txt",
        "information rows keep their text"
    );
}

/// AC-M7-510-1 (a), (b), (c): raw JSON arrays from `snapshots --json`, `list locks --json`,
/// empty `[]` and other JSON lists become readable sentences without JSON, while keeping `raw`.
#[test]
fn ac_m7_510_1_snapshots_and_locks_texts() {
    let snapshots_raw = r#"[{"time":"2026-11-30T09:00:00Z","tree":"abcd1234","paths":["/home/u/docs"],"hostname":"h","id":"1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b","short_id":"1a2b3c4d"}]"#;
    let locks_raw = r#"["0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","fedcba9876543210fedcba9876543210fedcba9876543210fedcba9876543210"]"#;
    let rows = log_rows(&lines(&[
        snapshots_raw,
        locks_raw,
        "[]",
        r#"[{"foo":"bar"}]"#,
    ]));
    assert_eq!(
        texts(&rows),
        vec![
            "Snapshots listed: 1 snapshot",
            "Locks listed: 2 locks",
            "restic output: empty list",
            "restic output: 1 entry",
        ],
        "(a, b) readable summaries"
    );
    assert!(
        rows.iter()
            .all(|r| r.level == "info" && !r.text.contains('{') && !r.text.contains('[')),
        "(a) info severity and no raw JSON brackets in shown texts"
    );
    assert_eq!(
        rows[0].raw, snapshots_raw,
        "(c) raw line kept for expert mode"
    );
}
