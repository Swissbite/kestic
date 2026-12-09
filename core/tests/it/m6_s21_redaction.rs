// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S21 (`AC-M6-21-3`, NFR-02): a plain path without a secret stays verbatim in log lines while
//! real secrets are redacted to `***REDACTED***`.

use kestic_core::clock::FakeClock;
use kestic_core::model::{Backup, Destination, DestinationKind, Run, Source};
use kestic_core::restic::redact_secrets;
use kestic_core::run::history::RunHistory;
use kestic_test_support::password::{assert_no_secret, strong_password};
use std::fs;
use tempfile::TempDir;
use time::macros::datetime;

/// AC-M6-21-3 (NFR-02): (a) a plain path without secret in a log line stays in plaintext (not
/// `***REDACTED***`), and (b) real secrets in the same line remain redacted.
#[test]
fn ac_m6_21_3_plain_path_stays_unredacted_while_secrets_are_redacted() {
    let repo_pw = strong_password();
    let backend_secret = strong_password();
    let plain_path = "/volume1/NetBackup/test-ssh-backup";
    let line_without_secret = format!(
        "Fatal: create repository at sftp://anna@nas:22/{plain_path} failed: MkdirAll {plain_path}/snapshots: permission denied"
    );

    // (a) Plain path without secret stays verbatim.
    let redacted_plain = redact_secrets(&line_without_secret, &[&repo_pw, &backend_secret]);
    assert!(
        redacted_plain == line_without_secret,
        "(a) plain path without secret was altered"
    );
    assert!(
        !redacted_plain.contains("***REDACTED***"),
        "(a) plain path unexpectedly redacted"
    );
    assert!(
        redacted_plain.contains(plain_path),
        "(a) plain path missing"
    );

    // (b) Real secrets in the log line are redacted while the plain path stays intact.
    let line_with_secrets = format!(
        "init at {plain_path} using repo_pw={repo_pw} and token={backend_secret} failed: permission denied"
    );
    let redacted_with_secrets = redact_secrets(&line_with_secrets, &[&repo_pw, &backend_secret]);
    assert!(
        redacted_with_secrets.contains(plain_path),
        "(a) plain path redacted alongside secrets"
    );
    assert_no_secret(
        &redacted_with_secrets,
        &repo_pw,
        "(b) repo secret in redacted line",
    );
    assert_no_secret(
        &redacted_with_secrets,
        &backend_secret,
        "(b) backend secret in redacted line",
    );
    assert!(
        redacted_with_secrets.contains("***REDACTED***"),
        "(b) missing redaction marker"
    );

    // Same invariant through RunHistory::write_redacted_log on disk.
    let dir = TempDir::new().expect("tempdir");
    let history = RunHistory::open(&dir.path().join("state")).expect("open history");
    let clock = FakeClock::new(datetime!(2026-12-01 09:00:00 UTC));
    let dest = Destination::new(
        "NAS",
        DestinationKind::Sftp {
            host: "nas.local".to_string(),
            port: 22,
            user: "anna".to_string(),
            path: plain_path.to_string(),
        },
    )
    .expect("dest");
    let backup = Backup::new("Docs", Source::folder("/home/anna/docs"), dest.id).expect("backup");
    let mut run = Run::new_backup(&clock, &backup).expect("run");
    run.finish_error(&clock, Some(1), None)
        .expect("finish error");
    let log_path = history
        .write_redacted_log(
            run.id(),
            &[line_without_secret.clone(), line_with_secrets],
            &[&repo_pw, &backend_secret],
        )
        .expect("write redacted log");
    let written = fs::read_to_string(&log_path).expect("read written log");
    let mut written_lines = written.lines();
    let first = written_lines.next().expect("first log line");
    let second = written_lines.next().expect("second log line");
    assert!(first == line_without_secret, "(a) disk log line altered");
    assert!(!first.contains("***REDACTED***"), "(a) disk log redacted");
    assert!(second.contains(plain_path), "(a) disk log lost plain path");
    assert_no_secret(second, &repo_pw, "(b) disk log repo secret");
    assert_no_secret(second, &backend_secret, "(b) disk log backend secret");
    assert!(
        second.contains("***REDACTED***"),
        "(b) disk log missing marker"
    );
}
