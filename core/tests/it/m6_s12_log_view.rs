// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S12: the log of a run as the run detail page reads it (entries with severity, message and
//! time, progress condensed per phase) and the result table of `prune --json`, from fixtures
//! and from real `prune` runs of restic 0.18.0 and the current version.

use crate::common;
use common::VersionDependent;

use common::execute_backup;
use kestic_core::clock::{Clock, FakeClock};
use kestic_core::maintenance::{
    PRUNE_JSON_MIN_VERSION, PruneTableRow, PruneTableRowKind, execute_prune, parse_prune_table,
};
use kestic_core::model::{Backup, Destination, DestinationKind, Run, Source};
use kestic_core::provider::ResolvedRestic;
use kestic_core::restic::{ResticCommandSpec, run_restic};
use kestic_core::run::history::RunHistory;
use kestic_core::run::log::{
    FileAction, LogEntry, LogMessage, LogSeverity, ProgressPhase, kestic_error_line, read_log,
    split_timed_line, timed_line,
};
use kestic_core::secrets::{InMemorySecretStore, SecretStore, SecretValue};
use kestic_test_support::password::{assert_no_secret, strong_password};
use kestic_test_support::tools::write_executable;
use std::fs;
use std::path::PathBuf;
use std::time::Instant;
use tempfile::TempDir;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;
use time::macros::datetime;

/// A clock that starts at a fixed time and moves on with the real time, so the time of a line
/// shows when it was read.
struct ElapsedClock {
    start: OffsetDateTime,
    since: Instant,
}

impl Clock for ElapsedClock {
    fn now_utc(&self) -> OffsetDateTime {
        self.start + self.since.elapsed()
    }
}

fn fixture_lines(name: &str) -> Vec<String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("read {}: {e}", path.display()))
        .lines()
        .map(ToOwned::to_owned)
        .collect()
}

fn lines(text: &[&str]) -> Vec<String> {
    text.iter().map(|l| (*l).to_string()).collect()
}

fn messages(entries: &[LogEntry]) -> Vec<&LogMessage> {
    entries.iter().map(|e| &e.message).collect()
}

/// A string as restic (Go's `encoding/json`) writes it inside a JSON message, without the
/// quotes: besides quotes, backslashes and control characters, Go escapes `<`, `>` and `&`.
fn go_json_escaped(text: &str) -> String {
    let quoted = serde_json::to_string(text).expect("encode");
    quoted[1..quoted.len() - 1]
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
}

/// AC-M6-12-1 (a): the JSON lines of a run (`status`, `verbose_status`, `summary`, `error`,
/// `exit_error` and the `forget --json` result) become messages with their values, not raw
/// JSON.
#[test]
fn ac_m6_12_1_a_json_lines_become_messages() {
    let log = lines(&[
        r#"{"message_type":"verbose_status","action":"new","item":"/home/u/docs/a.txt","duration":0.01,"data_size":12,"metadata_size":0,"total_files":1}"#,
        r#"{"message_type":"status","seconds_elapsed":3,"seconds_remaining":2,"percent_done":0.5,"total_files":4,"files_done":2,"total_bytes":2000,"bytes_done":1000}"#,
        r#"{"message_type":"error","error":{"message":"open /home/u/docs/b.txt: permission denied"},"during":"archival","item":"/home/u/docs/b.txt"}"#,
        r#"{"message_type":"summary","files_new":1,"files_changed":2,"files_unmodified":3,"dirs_new":0,"dirs_changed":1,"dirs_unmodified":0,"data_blobs":1,"tree_blobs":1,"data_added":4096,"total_files_processed":6,"total_bytes_processed":9000,"total_duration":4.2,"snapshot_id":"1a2b3c4d5e6f"}"#,
        r#"[{"tags":["kestic:bk_1"],"host":"h","paths":["/home/u/docs"],"keep":[{"id":"a"},{"id":"b"}],"remove":[{"id":"c"}],"reasons":[]}]"#,
        r#"{"message_type":"exit_error","code":3,"message":"Warning: at least one source file could not be read"}"#,
    ]);
    let entries = read_log(&log);
    assert_eq!(
        messages(&entries),
        vec![
            &LogMessage::File {
                action: FileAction::New,
                item: "/home/u/docs/a.txt".into()
            },
            &LogMessage::Progress {
                phase: ProgressPhase::BackingUp,
                percent: Some(50.0),
                files_done: 2,
                total_files: Some(4),
                bytes_done: 1000,
                total_bytes: Some(2000),
            },
            &LogMessage::Error {
                message: "open /home/u/docs/b.txt: permission denied".into(),
                item: Some("/home/u/docs/b.txt".into()),
            },
            &LogMessage::BackupSummary {
                files_new: 1,
                files_changed: 2,
                files_unmodified: 3,
                data_added: 4096,
                snapshot_id: Some("1a2b3c4d5e6f".into()),
            },
            &LogMessage::Retention {
                kept: 2,
                removed: 1
            },
            &LogMessage::ExitError {
                code: Some(3),
                message: "Warning: at least one source file could not be read".into(),
            },
        ],
        "(a) one message per line, with its values"
    );
    assert_eq!(
        entries.iter().map(|e| e.raw.as_str()).collect::<Vec<_>>(),
        log.iter().map(String::as_str).collect::<Vec<_>>(),
        "(a) each entry keeps its raw line for the log file and expert mode"
    );
    let restore = read_log(&lines(&[
        r#"{"message_type":"verbose_status","action":"restored","item":"/r/a.txt","size":5}"#,
        r#"{"message_type":"summary","seconds_elapsed":2,"total_files":3,"files_restored":3,"files_skipped":0,"total_bytes":15,"bytes_restored":15,"bytes_skipped":0}"#,
        r#"{"message_type":"summary","num_errors":0,"broken_packs":null,"suggest_repair_index":false,"suggest_prune":false}"#,
    ]));
    assert_eq!(
        messages(&restore),
        vec![
            &LogMessage::File {
                action: FileAction::Restored,
                item: "/r/a.txt".into()
            },
            &LogMessage::RestoreSummary {
                files_restored: 3,
                total_files: 3,
                bytes_restored: 15
            },
            &LogMessage::CheckSummary { errors: 0 },
        ],
        "(a) restore and check messages"
    );
    let prune = read_log(&fixture_lines("prune_restic_0.20.0.json"));
    assert_eq!(
        messages(&prune),
        vec![&LogMessage::PruneSummary {
            freed_bytes: 400_983
        }],
        "(a) prune summary"
    );
}

/// AC-M6-12-1 (b): a message type, an action or a summary Kestic does not know falls back to a
/// readable message with the type and the plain values (nested values left out), never the raw
/// JSON.
#[test]
fn ac_m6_12_1_b_unknown_messages_fall_back_to_their_values() {
    let entries = read_log(&lines(&[
        r#"{"message_type":"brand_new","count":3,"name":"x","nested":{"a":1},"flag":true}"#,
        r#"{"message_type":"verbose_status","action":"teleported","item":"/a"}"#,
        r#"{"message_type":"summary","things_done":7}"#,
        r#"{"no_type":"here"}"#,
    ]));
    assert_eq!(
        messages(&entries),
        vec![
            &LogMessage::Unknown {
                message_type: Some("brand_new".into()),
                fields: vec![
                    ("count".into(), "3".into()),
                    ("flag".into(), "true".into()),
                    ("name".into(), "x".into()),
                ],
            },
            &LogMessage::File {
                action: FileAction::Other("teleported".into()),
                item: "/a".into()
            },
            &LogMessage::OtherSummary(vec![("things_done".into(), "7".into())]),
            &LogMessage::Unknown {
                message_type: None,
                fields: vec![("no_type".into(), "here".into())],
            },
        ],
        "(b) readable fallback"
    );
    assert!(
        entries.iter().all(|e| e.severity == LogSeverity::Info),
        "(b) unknown messages are information"
    );
}

/// AC-M6-12-1 (c): a password that restic wrote JSON-escaped into a message (Go escapes `"`,
/// `\`, `<`, `>` and `&`) is redacted in the log file, so the decoded text of the log view
/// cannot reveal it either.
#[test]
fn ac_m6_12_1_c_secrets_stay_redacted_after_decoding() {
    let secret = strong_password();
    let dir = TempDir::new().expect("tempdir");
    let history = RunHistory::open(dir.path()).expect("history");
    let clock = FakeClock::new(datetime!(2026-11-30 10:00:00 UTC));
    let run = Run::new_maintenance(
        &clock,
        kestic_core::model::DestinationId::generate().expect("id"),
    )
    .expect("run");
    let escaped = go_json_escaped(&secret);
    let line = format!(
        r#"{{"message_type":"error","error":{{"message":"Fatal: login with {escaped} failed"}},"during":"archival","item":"/a"}}"#
    );
    let path = history
        .write_redacted_log(run.id(), &[line], &[&secret])
        .expect("write log");
    let written = fs::read_to_string(&path).expect("read log");
    assert_no_secret(&written, &secret, "(c) log file");
    let entries = read_log(&written.lines().map(ToOwned::to_owned).collect::<Vec<_>>());
    assert_eq!(entries.len(), 1, "(c) the line is read");
    assert_no_secret(&format!("{entries:?}"), &secret, "(c) decoded log entries");
    let LogMessage::Error { message, .. } = &entries[0].message else {
        panic!("(c) an error message: {entries:?}");
    };
    assert!(
        message.contains("***REDACTED***"),
        "(c) the decoded message shows where the secret was: {message}"
    );
}

/// AC-M6-12-2 (a): the severity comes from the structure of a line: an `error` message and an
/// `exit_error` are errors (an `exit_error` with code 3, a snapshot with unreadable files, a
/// warning), a text line beginning with `Fatal:` an error and one beginning with
/// `Warning:` or `Ignoring` a warning, while (b) a file whose name contains «error» or
/// «warning» stays information.
#[test]
fn ac_m6_12_2_severity_from_the_structure_not_from_substrings() {
    let entries = read_log(&lines(&[
        r#"{"message_type":"error","error":{"message":"open /a: permission denied"},"during":"archival","item":"/a"}"#,
        r#"{"message_type":"exit_error","code":1,"message":"Fatal: repository does not exist"}"#,
        "Fatal: unable to open config file",
        "Warning: at least one source file could not be read",
        r#"Ignoring "abc": failed to load snapshot"#,
        r#"{"message_type":"verbose_status","action":"new","item":"/home/u/error_warning.txt"}"#,
        "loading all snapshots...",
        r#"{"message_type":"exit_error","code":3,"message":"Warning: at least one source file could not be read"}"#,
    ]));
    let severities: Vec<LogSeverity> = entries.iter().map(|e| e.severity).collect();
    assert_eq!(
        severities[..5],
        [
            LogSeverity::Error,
            LogSeverity::Error,
            LogSeverity::Error,
            LogSeverity::Warning,
            LogSeverity::Warning,
        ],
        "(a) severity from message type and text prefix"
    );
    assert_eq!(
        severities[5..7],
        [LogSeverity::Info, LogSeverity::Info],
        "(b) a file name with «error» is no error"
    );
    assert_eq!(
        severities[7],
        LogSeverity::Warning,
        "(a) exit code 3 is a warning, like the run"
    );
}

/// AC-M6-12-2 (a): a failure Kestic writes into the log itself (a restic call that failed, a
/// restore target it refused) is an error, whatever its text begins with.
#[test]
fn ac_m6_12_2_a_kestic_failures_are_errors() {
    let at = datetime!(2026-11-30 10:15:02 UTC);
    let entries = read_log(&[
        kestic_error_line(at, "restic failed (exit 1): boom"),
        kestic_error_line(at, "invalid restore target /x: not writable"),
    ]);
    let severities: Vec<LogSeverity> = entries.iter().map(|e| e.severity).collect();
    assert_eq!(
        severities,
        vec![LogSeverity::Error, LogSeverity::Error],
        "(a) Kestic's own failure lines are errors"
    );
    assert_eq!(
        entries[0].at,
        Some(at),
        "(a) with the time they were written"
    );
}

/// AC-M6-12-1 (a), AC-M6-12-5 (b): restic leaves the zero counts out of the messages of a
/// restore, so a `status` without restored files, or a `summary` of a restore that restored
/// nothing, is still read as the restore's when another line of the log shows it is a restore.
#[test]
fn ac_m6_12_1_a_restore_lines_without_restored_counts() {
    let entries = read_log(&lines(&[
        r#"{"message_type":"status","percent_done":0,"total_files":1,"total_bytes":60000000}"#,
        r#"{"message_type":"status","percent_done":1,"total_files":1,"files_skipped":300,"bytes_skipped":60000000}"#,
        r#"{"message_type":"summary","seconds_elapsed":1,"total_files":300,"files_skipped":300,"total_bytes":60000000,"bytes_skipped":60000000}"#,
    ]));
    assert_eq!(entries.len(), 2, "(5b) one progress row and the summary");
    assert!(
        matches!(
            entries[0].message,
            LogMessage::Progress {
                phase: ProgressPhase::Restoring,
                ..
            }
        ),
        "(1a) restore progress, not a backup scan: {:?}",
        entries[0].message
    );
    assert!(
        matches!(
            entries[1].message,
            LogMessage::RestoreSummary {
                files_restored: 0,
                total_files: 300,
                ..
            }
        ),
        "(1a) the summary of a restore that restored nothing: {:?}",
        entries[1].message
    );
}

/// AC-M6-12-4 (a): the `summary` of `prune --json` (restic 0.20.0 fixture) gives the rows
/// repacked, removed, deleted, total freed, remaining and unused after prune with blobs and size.
#[test]
fn ac_m6_12_4_a_prune_table_from_json_fixture() {
    let table = parse_prune_table(&fixture_lines("prune_restic_0.20.0.json")).expect("table");
    let row = |kind, blobs, bytes| PruneTableRow { kind, blobs, bytes };
    assert_eq!(
        table.rows,
        vec![
            row(PruneTableRowKind::Repacked, Some(3), 1_000_312),
            row(PruneTableRowKind::Removed, Some(2), 400_096),
            row(PruneTableRowKind::Deleted, Some(3), 887),
            row(PruneTableRowKind::TotalFreed, Some(5), 400_983),
            row(PruneTableRowKind::Remaining, Some(5), 600_929),
            row(PruneTableRowKind::UnusedAfterPrune, None, 0),
        ],
        "(a) rows and columns"
    );
}

/// AC-M6-12-4 (c): the text output of `prune` of restic 0.18.0 and 0.19.1 gives no table, and
/// its lines stay text lines in the log (no further text parsing); a backup or check summary is
/// no prune table either.
#[test]
fn ac_m6_12_4_c_no_table_without_prune_json() {
    for name in ["prune_restic_0.18.0.txt", "prune_restic_0.19.1.txt"] {
        let text = fixture_lines(name);
        assert_eq!(parse_prune_table(&text), None, "(c) {name}: no table");
        let entries = read_log(&text);
        assert!(
            entries.iter().any(|e| matches!(
                &e.message,
                LogMessage::Text(t) if t.starts_with("total prune:")
            )),
            "(c) {name}: the summary stays a text line"
        );
    }
    let others = lines(&[
        r#"{"message_type":"summary","files_new":1,"data_added":5}"#,
        r#"{"message_type":"summary","num_errors":0}"#,
    ]);
    assert_eq!(parse_prune_table(&others), None, "(c) other summaries");
}

/// AC-M6-12-4 (a), (c) with real restic: `prune` of restic 0.20.0 and later yields the table,
/// restic 0.18.0 does not.
#[test]
fn ac_m6_12_4_prune_table_from_real_prune() {
    for (label, restic_bin) in common::restic_binaries_all(VersionDependent::Prune) {
        let dir = TempDir::new().expect("tempdir");
        let src_dir = dir.path().join("src");
        fs::create_dir_all(&src_dir).expect("mkdir src");
        fs::write(src_dir.join("data.txt"), b"prune table data").expect("write");
        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-11-30 12:00:00 UTC));
        let runtime = rig.runtime();
        let (dest, _pw) = rig.local_repo("Local", &dir.path().join("repo"));
        let backup = Backup::new("Prune", Source::folder(&src_dir), dest.id.clone()).expect("bk");
        let state_dir = dir.path().join("state");
        let res = execute_backup(&backup, &dest, &state_dir, &runtime, None, &[], |_| {})
            .expect("backup");
        assert_eq!(res.exit_code, 0, "{label}: backup");
        let prune = execute_prune(&dest, &runtime, None, &[]).expect("prune");
        assert_eq!(prune.exit_code, 0, "{label}: prune");
        let table = parse_prune_table(&prune.log_lines);
        if rig.resolved.version >= PRUNE_JSON_MIN_VERSION {
            let table = table.unwrap_or_else(|| panic!("{label}: (a) table"));
            assert_eq!(table.rows.len(), 6, "{label}: (a) six rows");
            assert_eq!(
                table.rows[3].kind,
                PruneTableRowKind::TotalFreed,
                "{label}: (a) total freed row"
            );
        } else {
            assert_eq!(table, None, "{label}: (c) no table");
        }
    }
}

/// AC-M6-12-5 (b): `status` lines become one entry per phase (scanning, then backing up) with
/// the values and time of the phase's last line, and text progress lines one entry per phase.
#[test]
fn ac_m6_12_5_b_progress_condensed_per_phase() {
    let status = fixture_lines("backup_progress_search_then_count.ndjson");
    let entries = read_log(&status);
    let phases: Vec<ProgressPhase> = entries
        .iter()
        .filter_map(|e| match e.message {
            LogMessage::Progress { phase, .. } => Some(phase),
            _ => None,
        })
        .collect();
    assert_eq!(
        phases,
        vec![ProgressPhase::Scanning, ProgressPhase::BackingUp],
        "(b) one entry per backup phase"
    );
    let last_scan_elapsed = 8;
    assert_eq!(
        entries[0].elapsed_secs,
        Some(last_scan_elapsed),
        "(b) the scanning entry shows the last scanning line"
    );
    let LogMessage::Progress { percent, .. } = entries[0].message else {
        panic!("progress");
    };
    assert_eq!(percent, None, "(b) no percentage while scanning");

    let interleaved = read_log(&lines(&[
        r#"{"message_type":"status","seconds_elapsed":1,"seconds_remaining":9,"percent_done":0.1,"total_files":10,"files_done":1,"total_bytes":100,"bytes_done":10}"#,
        r#"{"message_type":"error","error":{"message":"open /a: permission denied"},"during":"archival","item":"/a"}"#,
        r#"{"message_type":"status","seconds_elapsed":5,"seconds_remaining":1,"percent_done":0.9,"total_files":10,"files_done":9,"total_bytes":100,"bytes_done":90}"#,
    ]));
    assert_eq!(
        interleaved.len(),
        2,
        "(b) an error between two status lines does not split the phase"
    );
    assert_eq!(
        interleaved[1].elapsed_secs,
        Some(5),
        "(b) the phase entry moves to its last line"
    );

    let prune = read_log(&fixture_lines("prune_restic_0.19.1.txt"));
    let progress: Vec<(&str, Option<u64>)> = prune
        .iter()
        .filter_map(|e| match &e.message {
            LogMessage::TextProgress(t) => Some((t.as_str(), e.elapsed_secs)),
            _ => None,
        })
        .collect();
    assert_eq!(
        progress,
        vec![
            ("100.00%  1 / 1 snapshots", Some(0)),
            ("100.00%  6 / 6 packs processed", Some(0)),
            ("100.00%  1 / 1 packs repacked", Some(0)),
            ("100.00%  4 / 4 indexes processed", Some(0)),
            ("100.00%  4 / 4 old indexes deleted", Some(0)),
            ("100.00%  3 / 3 files deleted", Some(0)),
        ],
        "(b) text progress without its time, one per phase"
    );
    let repeated = read_log(&lines(&[
        "repacking packs",
        "[0:01] 10.00%  1 / 10 packs repacked",
        "[1:02:03] 100.00%  10 / 10 packs repacked",
        "rebuilding index",
    ]));
    assert_eq!(
        messages(&repeated),
        vec![
            &LogMessage::Text("repacking packs".into()),
            &LogMessage::TextProgress("100.00%  10 / 10 packs repacked".into()),
            &LogMessage::Text("rebuilding index".into()),
        ],
        "(b) repeated progress of one phase condensed"
    );
    assert_eq!(
        repeated[1].elapsed_secs,
        Some(3723),
        "(b) time of the last line"
    );
    assert!(
        prune.iter().all(|e| !e.raw.trim().is_empty()),
        "empty lines are no entries"
    );
    let first = datetime!(2026-11-30 10:15:01 UTC);
    let last = datetime!(2026-11-30 10:15:09 UTC);
    let timed = read_log(&[
        timed_line(first, "[0:01] 10.00%  1 / 10 packs repacked"),
        timed_line(last, "[0:09] 100.00%  10 / 10 packs repacked"),
    ]);
    assert_eq!(timed.len(), 1, "(b) timed progress lines condensed");
    assert_eq!(
        timed[0].at,
        Some(last),
        "(b) the condensed entry has the time of its last line"
    );
}

/// AC-M6-12-5 (a): Kestic records the time it read each line of restic's output, stdout and
/// stderr in the order restic wrote them; the log file holds the time before each line, and
/// the log view reads it back. A log written before has no times.
#[test]
fn ac_m6_12_5_a_each_line_keeps_the_time_it_was_read() {
    let dir = TempDir::new().expect("tempdir");
    let bin = dir.path().join("restic");
    write_executable(
        &bin,
        "#!/bin/sh\necho 'out 1'\nsleep 0.3\necho 'err 1' >&2\nsleep 0.3\necho 'out 2'\nexit 0\n",
    );
    let resolved = ResolvedRestic {
        binary: bin,
        version: semver::Version::new(0, 18, 0),
    };
    let dest = Destination::new(
        "Local",
        DestinationKind::Local {
            path: dir.path().join("repo"),
        },
    )
    .expect("destination");
    let store = InMemorySecretStore::new();
    store
        .set_secret(
            dest.id.as_str(),
            kestic_core::restic::SECRET_KIND_REPO,
            &SecretValue::from_str_secret(strong_password()),
        )
        .expect("password");
    let start = datetime!(2026-11-30 10:15:00 UTC);
    let clock = ElapsedClock {
        start,
        since: Instant::now(),
    };
    let spec = ResticCommandSpec::for_destination(
        &resolved.binary,
        dir.path().join("kestic"),
        &dest,
        vec!["prune".to_string()],
    );
    let res = run_restic(&spec, &dest, Some(&store), &clock, None, &[], |_| {}).expect("run");
    assert_eq!(
        res.log_lines,
        vec!["out 1", "err 1", "out 2"],
        "(a) stdout and stderr lines in the order restic wrote them"
    );
    assert_eq!(
        res.log_times.len(),
        res.log_lines.len(),
        "(a) a time for every line"
    );
    // restic waits 0.3 s before each of the second and the third line.
    let pause = time::Duration::milliseconds(250);
    assert!(
        res.log_times[1] - res.log_times[0] >= pause,
        "(a) the second line has the time it was read, not that of the first: {:?}",
        res.log_times
    );
    assert!(
        res.log_times[2] - res.log_times[1] >= pause,
        "(a) the third line has the time it was read, not that of the second: {:?}",
        res.log_times
    );
    let timed = res.timed_log_lines();
    // The log file holds the time in whole seconds.
    let whole = |at: OffsetDateTime| at.replace_nanosecond(0).expect("whole seconds");
    let stamp = |i: usize| whole(res.log_times[i]).format(&Rfc3339).expect("format");
    assert_eq!(
        timed[1],
        format!("{}\terr 1", stamp(1)),
        "(a) the log file line begins with the time, then a tab"
    );
    let entries = read_log(&timed);
    let times: Vec<Option<OffsetDateTime>> = entries.iter().map(|e| e.at).collect();
    assert_eq!(
        times,
        res.log_times
            .iter()
            .map(|at| Some(whole(*at)))
            .collect::<Vec<_>>(),
        "(a) the log view reads the time of each line"
    );
    assert_eq!(
        entries[1].message,
        LogMessage::Text("err 1".into()),
        "(a) the time is not part of the text"
    );
    let older = read_log(&res.log_lines);
    assert!(
        older.iter().all(|e| e.at.is_none()),
        "(a) a line of an older log has no time"
    );
    assert_eq!(
        split_timed_line("2026-11-30 not a time\tout"),
        (None, "2026-11-30 not a time\tout"),
        "(a) a tab without a time before it stays part of the line"
    );
}

/// The redaction before the log is written also covers a line that begins with its time: the
/// secret is gone, the time stays readable.
#[test]
fn ac_m6_12_1_c_timed_line_still_redacts() {
    let secret = strong_password();
    let dir = TempDir::new().expect("tempdir");
    let history = RunHistory::open(dir.path()).expect("history");
    let clock = FakeClock::new(datetime!(2026-11-30 10:00:00 UTC));
    let run = Run::new_maintenance(
        &clock,
        kestic_core::model::DestinationId::generate().expect("id"),
    )
    .expect("run");
    let at = datetime!(2026-11-30 10:15:02 UTC);
    let line = timed_line(at, &format!("Fatal: login with {secret} failed"));
    let path = history
        .write_redacted_log(run.id(), &[line], &[&secret])
        .expect("write log");
    let written = fs::read_to_string(&path).expect("read log");
    assert_no_secret(&written, &secret, "(c) log file");
    assert_eq!(
        written, "2026-11-30T10:15:02Z\tFatal: login with ***REDACTED*** failed\n",
        "(c) the line keeps its time and loses the secret"
    );
    let entries = read_log(&written.lines().map(ToOwned::to_owned).collect::<Vec<_>>());
    assert_eq!(entries[0].at, Some(at), "(c) the time is read back");

    let short_secret = "20";
    let short_line = timed_line(at, "Fatal: 20 failed");
    let short_path = history
        .write_redacted_log(run.id(), &[short_line], &[short_secret])
        .expect("write short secret log");
    let short_written = fs::read_to_string(&short_path).expect("read short secret log");
    assert_eq!(
        short_written, "2026-11-30T10:15:02Z\tFatal: ***REDACTED*** failed\n",
        "(c) short secret in message must not corrupt the timestamp prefix"
    );
    let short_entries = read_log(
        &short_written
            .lines()
            .map(ToOwned::to_owned)
            .collect::<Vec<_>>(),
    );
    assert_eq!(
        short_entries[0].at,
        Some(at),
        "(c) timestamp remains parseable"
    );
}

/// AC-M7-510-1 (a), (b), (c): raw JSON arrays from `snapshots --json`, `list locks --json`, empty
/// `[]` and other non-`forget` JSON lists are summarized as `Info` entries rather than printed
/// verbatim as raw JSON blobs, while keeping `raw` intact.
#[test]
fn ac_m7_510_1_raw_json_arrays_are_summarized() {
    let snapshots_raw = r#"[{"time":"2026-11-30T09:00:00Z","tree":"abcd1234","paths":["/home/u/docs"],"hostname":"h","username":"u","uid":1000,"gid":1000,"id":"1a2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b","short_id":"1a2b3c4d"},{"time":"2026-11-30T09:05:00Z","tree":"efgh5678","paths":["/home/u/docs"],"hostname":"h","username":"u","uid":1000,"gid":1000,"id":"2b3c4d5e6f7a8b9c0d1e2f3a4b5c6d7e8f9a0b1c2d3e4f5a6b7c8d9e0f1a2b3c","short_id":"2b3c4d5e"}]"#;
    let locks_raw = r#"["0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"]"#;
    let other_raw = r#"[{"key":"value"},{"key":"other"}]"#;
    let non_forget_keep_snap = r#"[{"id":"1a2b","time":"2026-11-30T09:00:00Z","keep":true}]"#;
    let non_forget_keep_other = r#"[{"keep":"yes"}]"#;
    let log = lines(&[
        snapshots_raw,
        locks_raw,
        "[]",
        other_raw,
        non_forget_keep_snap,
        non_forget_keep_other,
    ]);
    let entries = read_log(&log);
    assert_eq!(
        messages(&entries),
        vec![
            &LogMessage::Snapshots { count: 2 },
            &LogMessage::Locks { count: 1 },
            &LogMessage::JsonList { count: 0 },
            &LogMessage::JsonList { count: 2 },
            &LogMessage::Snapshots { count: 1 },
            &LogMessage::JsonList { count: 1 },
        ],
        "(a, b) JSON arrays summarized without false retention"
    );
    assert!(
        entries.iter().all(|e| e.severity == LogSeverity::Info),
        "(a) severity stays Info"
    );
    assert_eq!(entries[0].raw, snapshots_raw, "(c) raw snapshot JSON kept");
    assert_eq!(entries[1].raw, locks_raw, "(c) raw lock JSON kept");

    let non_forget = read_log(&lines(&[
        r#"[{"keep":true,"id":"1a2b","time":"2026-11-30T09:00:00Z"}]"#,
        r#"[{"keep":"daily"}]"#,
    ]));
    assert_eq!(
        messages(&non_forget),
        vec![
            &LogMessage::Snapshots { count: 1 },
            &LogMessage::JsonList { count: 1 },
        ],
        "(b) non-array keep field must not trigger Retention"
    );
}
