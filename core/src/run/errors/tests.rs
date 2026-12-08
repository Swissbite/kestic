// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::clock::FakeClock;
use crate::model::{PendingReason, RestoreStats, RunStatus};
use crate::restic::ResticFailureKind;

fn sample_run(status: RunStatus, exit_code: Option<i32>) -> Run {
    let clock = FakeClock::new(time::macros::datetime!(2026-12-01 10:00 UTC));
    let dest = DestinationId::generate().expect("id");
    let mut run = Run::new_meta(&clock, dest, None).expect("run");
    run.status = status;
    run.exit_code = exit_code;
    run
}

/// AC-M7-511-2 (a): structured `run.error_kind` takes precedence over `summary_message`.
#[test]
fn ac_511_2_structured_error_kind_takes_precedence_over_summary_text() {
    let mut cert = sample_run(RunStatus::Error, Some(1));
    cert.error_kind = Some(ErrorKind::CertificateUntrusted);
    cert.summary_message = Some("custom translated summary".to_string());
    assert!(run_blocks_schedule(&cert, Transport::Other));
    let info = extract_last_run_error_info(Some(&cert), Transport::Other, false, None);
    assert_eq!(info.error_kind, Some(ErrorKind::CertificateUntrusted));
    assert!(info.blocks_schedule);

    let mut append = sample_run(RunStatus::Warning, Some(0));
    append.error_kind = Some(ErrorKind::AppendOnly);
    append.summary_message = Some("custom translated summary".to_string());
    let info = extract_last_run_error_info(Some(&append), Transport::Other, true, None);
    assert_eq!(info.error_kind, Some(ErrorKind::AppendOnly));

    let mut missing = sample_run(RunStatus::Error, Some(1));
    missing.error_kind = Some(ErrorKind::SnapshotMissing);
    missing.summary_message = Some("custom translated summary".to_string());
    assert!(!run_blocks_schedule(&missing, Transport::Other));
    let info = extract_last_run_error_info(Some(&missing), Transport::Other, false, None);
    assert_eq!(info.error_kind, Some(ErrorKind::SnapshotMissing));
    assert_eq!(
        classify_run(&missing, 1, Transport::Other).kind,
        ResticFailureKind::SnapshotMissing
    );
}

/// AC-M7-511-2 (b): localized `summary_message` strings are never matched when `error_kind` is
/// absent (Q3=A); exit code / `pending_forget` / `Unknown` determines the classification.
#[test]
fn ac_511_2_drops_summary_string_matching_in_favor_of_structured_codes() {
    for kind in [
        ErrorKind::CertificateUntrusted,
        ErrorKind::AppendOnly,
        ErrorKind::SnapshotMissing,
    ] {
        let english = kind.message(None, false).english();
        let mut err_run = sample_run(RunStatus::Error, Some(1));
        err_run.summary_message = Some(english.clone());
        assert!(
            !run_blocks_schedule(&err_run, Transport::Other),
            "summary text alone must not block schedule"
        );
        assert_eq!(
            error_run_kind(&err_run, Transport::Other),
            ErrorKind::Unknown,
            "summary text alone must fall back to exit-code classification"
        );

        let mut warn_run = sample_run(RunStatus::Warning, Some(0));
        warn_run.summary_message = Some(english);
        let info = extract_last_run_error_info(Some(&warn_run), Transport::Other, false, None);
        assert_eq!(info.error_kind, Some(ErrorKind::Unknown));
    }
}

/// AC-M7-511-2 (a): permanent vs. transient exit codes, exit-less pending reasons, unreadable
/// log items, and restore error kinds.
#[test]
fn ac_511_2_exit_codes_unreadable_lines_and_restore_error_kind() {
    let wrong_pw = sample_run(RunStatus::Error, Some(12));
    assert!(run_blocks_schedule(&wrong_pw, Transport::Other));
    let info = extract_last_run_error_info(Some(&wrong_pw), Transport::Other, false, None);
    assert!(info.wrong_password);
    assert_eq!(info.error_kind, Some(ErrorKind::WrongPassword));

    let mut preflight_fail = sample_run(RunStatus::Error, None);
    preflight_fail.pending_reason = Some(PendingReason::DestinationUnreachable);
    assert!(!run_blocks_schedule(&preflight_fail, Transport::Other));
    assert_eq!(
        error_run_kind(&preflight_fail, Transport::Other),
        ErrorKind::DestinationUnreachable
    );

    let items = unreadable_items_from_lines([
        "2026-12-01T10:00:00Z\t{\"message_type\":\"error\",\"error\":{\"message\":\"permission denied\"},\"during\":\"archival\",\"item\":\"/home/a/secret\"}",
        r#"{"message_type":"summary","files_new":1}"#,
    ]);
    assert_eq!(items, vec!["/home/a/secret".to_string()]);

    let dest = DestinationId::generate().expect("id");
    let clock = FakeClock::new(time::macros::datetime!(2026-12-01 10:00 UTC));
    let mut restore_new = Run::new_restore(&clock, dest.clone(), None).expect("restore");
    restore_new.status = RunStatus::Error;
    restore_new.restore = Some(RestoreStats {
        error_kind: Some(ErrorKind::InvalidTarget),
        ..RestoreStats::default()
    });
    assert_eq!(
        restore_error_kind(&restore_new, &[]),
        Some(ErrorKind::InvalidTarget)
    );

    let mut restore_old = Run::new_restore(&clock, dest, None).expect("restore");
    restore_old.status = RunStatus::Error;
    restore_old.restore = Some(RestoreStats::default());
    assert_eq!(
        restore_error_kind(
            &restore_old,
            &["error_kind: path_not_in_snapshot".to_string()]
        ),
        Some(ErrorKind::PathNotInSnapshot)
    );
    assert_eq!(
        restore_error_kind(&restore_old, &[]),
        Some(ErrorKind::Unknown)
    );

    let mut ok_restore =
        Run::new_restore(&clock, DestinationId::generate().expect("id"), None).expect("restore");
    ok_restore.status = RunStatus::Ok;
    assert_eq!(restore_error_kind(&ok_restore, &[]), None);
}

/// AC-M7-511-2 (a), (b): all structured `error_kind` codes map directly without re-scanning
/// localized `summary_message` text, including `AuthFailed`, `WrongPassword`, `RepoMissing`,
/// `HostKey*`, `Unknown`, `AppendOnly` warnings, and `run_detail_error_info`.
#[test]
fn ac_511_2_all_structured_error_kinds_and_recovery_actions() {
    let mut auth = sample_run(RunStatus::Error, Some(1));
    auth.error_kind = Some(ErrorKind::AuthFailed);
    auth.summary_message = Some("Login to the destination failed".to_string());
    assert!(run_blocks_schedule(&auth, Transport::Other));
    let info = extract_last_run_error_info(Some(&auth), Transport::Other, false, None);
    assert_eq!(info.error_kind, Some(ErrorKind::AuthFailed));
    assert!(info.blocks_schedule);

    let mut wrong_pw = sample_run(RunStatus::Error, Some(1));
    wrong_pw.error_kind = Some(ErrorKind::WrongPassword);
    wrong_pw.summary_message = Some("Falsches Passwort".to_string());
    assert!(run_blocks_schedule(&wrong_pw, Transport::Other));
    assert_eq!(
        run_recovery_action(&wrong_pw, Transport::Other, &[]),
        Some(RecoveryAction::UpdateStoredPassword)
    );
    let info = extract_last_run_error_info(Some(&wrong_pw), Transport::Other, false, None);
    assert!(info.wrong_password);
    assert_eq!(
        info.error_action,
        Some(RecoveryAction::UpdateStoredPassword)
    );

    for kind in [
        ErrorKind::RepoMissing,
        ErrorKind::HostKeyUnknown,
        ErrorKind::HostKeyChanged,
    ] {
        let mut r = sample_run(RunStatus::Error, Some(1));
        r.error_kind = Some(kind);
        r.summary_message = Some("lokalisierte Meldung".to_string());
        assert!(run_blocks_schedule(&r, Transport::Sftp));
    }

    // Stored `Unknown` must not re-match backend keywords inside file paths in `summary_message`.
    let mut unknown = sample_run(RunStatus::Error, Some(1));
    unknown.error_kind = Some(ErrorKind::Unknown);
    unknown.summary_message = Some("/srv/forbidden/file: disk full".to_string());
    assert!(!run_blocks_schedule(&unknown, Transport::Other));
    assert_eq!(
        error_run_kind(&unknown, Transport::Other),
        ErrorKind::Unknown
    );

    // Warning with exit 3 and `AppendOnly` must not suggest `AddToExcludes` or override kind.
    let mut append_warn = sample_run(RunStatus::Warning, Some(3));
    append_warn.error_kind = Some(ErrorKind::AppendOnly);
    append_warn.summary_message = Some("Das Ziel erlaubt nur das Hinzufügen.".to_string());
    assert_eq!(
        run_recovery_action(&append_warn, Transport::Other, &[]),
        None
    );
    let detail = run_detail_error_info(&append_warn, Transport::Other, &[]);
    assert_eq!(detail.error_kind, Some(ErrorKind::AppendOnly));
    assert_eq!(detail.error_action, None);
}
