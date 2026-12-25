// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::clock::FakeClock;
use crate::model::{PendingReason, RestoreStats, RunKind, RunStatus};
use crate::restic::ResticFailureKind;
use crate::run::model::RunWire;

fn sample_run(
    status: RunStatus,
    exit_code: Option<i32>,
    error_kind: Option<ErrorKind>,
    summary: Option<&str>,
) -> Run {
    let clock = FakeClock::new(time::macros::datetime!(2026-12-01 10:00 UTC));
    let dest = DestinationId::generate().expect("id");
    let mut run = Run::new_meta(&clock, dest, None).expect("run");
    if let Some(msg) = summary {
        run.set_summary_message(Some(msg.to_string()));
    }
    match status {
        RunStatus::Error => run
            .finish_error(&clock, exit_code, error_kind)
            .expect("err"),
        RunStatus::Warning => run
            .finish_warning(&clock, exit_code, error_kind)
            .expect("warn"),
        RunStatus::Ok => run.finish_ok(&clock, exit_code).expect("ok"),
        _ => unreachable!(),
    }
    run
}

/// AC-M7-511-2 (a): structured `run.error_kind` takes precedence over `summary_message`.
#[test]
fn ac_511_2_structured_error_kind_takes_precedence_over_summary_text() {
    let cert = sample_run(
        RunStatus::Error,
        Some(1),
        Some(ErrorKind::CertificateUntrusted),
        Some("custom translated summary"),
    );
    assert!(run_blocks_schedule(&cert, Transport::Other));
    let info = extract_last_run_error_info(Some(&cert), Transport::Other, false, None);
    assert_eq!(info.error_kind, Some(ErrorKind::CertificateUntrusted));
    assert!(info.blocks_schedule);

    let append = sample_run(
        RunStatus::Warning,
        Some(0),
        Some(ErrorKind::AppendOnly),
        Some("custom translated summary"),
    );
    let info = extract_last_run_error_info(Some(&append), Transport::Other, true, None);
    assert_eq!(info.error_kind, Some(ErrorKind::AppendOnly));

    let missing = sample_run(
        RunStatus::Error,
        Some(1),
        Some(ErrorKind::SnapshotMissing),
        Some("custom translated summary"),
    );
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
        let err_run = sample_run(RunStatus::Error, Some(1), None, Some(&english));
        assert!(
            !run_blocks_schedule(&err_run, Transport::Other),
            "summary text alone must not block schedule"
        );
        assert_eq!(
            error_run_kind(&err_run, Transport::Other),
            ErrorKind::Unknown,
            "summary text alone must fall back to exit-code classification"
        );

        let warn_run = sample_run(RunStatus::Warning, Some(0), None, Some(&english));
        let info = extract_last_run_error_info(Some(&warn_run), Transport::Other, false, None);
        assert_eq!(info.error_kind, Some(ErrorKind::Unknown));
    }
}

/// AC-M7-511-2 (a): permanent vs. transient exit codes, legacy exit-less pending reasons,
/// unreadable log items, and restore error kinds.
#[test]
fn ac_511_2_exit_codes_unreadable_lines_and_restore_error_kind() {
    let wrong_pw = sample_run(RunStatus::Error, Some(12), None, None);
    assert!(run_blocks_schedule(&wrong_pw, Transport::Other));
    let info = extract_last_run_error_info(Some(&wrong_pw), Transport::Other, false, None);
    assert!(info.wrong_password);
    assert_eq!(info.error_kind, Some(ErrorKind::WrongPassword));

    let dest = DestinationId::generate().expect("id");
    let clock = FakeClock::new(time::macros::datetime!(2026-12-01 10:00 UTC));
    let seed = Run::new_meta(&clock, dest.clone(), None).expect("run");
    let preflight_fail = Run::from_wire(
        RunWire {
            id: seed.id().clone(),
            kind: RunKind::Meta { backup_id: None },
            destination_id: dest.clone(),
            status: RunStatus::Error,
            pending_reason: Some(PendingReason::DestinationUnreachable),
            started_at: seed.started_at(),
            finished_at: None,
            duration_ms: None,
            exit_code: None,
            error_kind: None,
            interruption_reason: None,
            summary_message: None,
            commands: Vec::new(),
            stats: None,
            maintenance: None,
            restore: None,
            log_path: None,
        },
        true,
    )
    .expect("legacy preflight row normalizes");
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

    let mut restore_new = Run::new_restore(&clock, dest.clone(), None).expect("restore");
    restore_new
        .set_restore_stats(RestoreStats {
            error_kind: Some(ErrorKind::InvalidTarget),
            ..RestoreStats::default()
        })
        .expect("stats");
    restore_new
        .finish_error(&clock, None, None)
        .expect("finish error");
    assert_eq!(
        restore_error_kind(&restore_new, &[]),
        Some(ErrorKind::InvalidTarget)
    );

    let mut restore_old = Run::new_restore(&clock, dest, None).expect("restore");
    restore_old
        .set_restore_stats(RestoreStats::default())
        .expect("stats");
    restore_old
        .finish_error(&clock, None, None)
        .expect("finish error");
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
    ok_restore.finish_ok(&clock, Some(0)).expect("ok");
    assert_eq!(restore_error_kind(&ok_restore, &[]), None);
}

/// AC-M7-511-2 (a), (b): all structured `error_kind` codes map directly without re-scanning
/// localized `summary_message` text, including `AuthFailed`, `WrongPassword`, `RepoMissing`,
/// `HostKey*`, `Unknown`, `AppendOnly` warnings, and `run_detail_error_info`.
#[test]
fn ac_511_2_all_structured_error_kinds_and_recovery_actions() {
    let auth = sample_run(
        RunStatus::Error,
        Some(1),
        Some(ErrorKind::AuthFailed),
        Some("Login to the destination failed"),
    );
    assert!(run_blocks_schedule(&auth, Transport::Other));
    let info = extract_last_run_error_info(Some(&auth), Transport::Other, false, None);
    assert_eq!(info.error_kind, Some(ErrorKind::AuthFailed));
    assert!(info.blocks_schedule);

    let wrong_pw = sample_run(
        RunStatus::Error,
        Some(1),
        Some(ErrorKind::WrongPassword),
        Some("Falsches Passwort"),
    );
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
        let r = sample_run(
            RunStatus::Error,
            Some(1),
            Some(kind),
            Some("lokalisierte Meldung"),
        );
        assert!(run_blocks_schedule(&r, Transport::Sftp));
    }

    // Stored `Unknown` must not re-match backend keywords inside file paths in `summary_message`.
    let unknown = sample_run(
        RunStatus::Error,
        Some(1),
        Some(ErrorKind::Unknown),
        Some("/srv/forbidden/file: disk full"),
    );
    assert!(!run_blocks_schedule(&unknown, Transport::Other));
    assert_eq!(
        error_run_kind(&unknown, Transport::Other),
        ErrorKind::Unknown
    );

    // Warning with exit 3 and `AppendOnly` must not suggest `AddToExcludes` or override kind.
    let append_warn = sample_run(
        RunStatus::Warning,
        Some(3),
        Some(ErrorKind::AppendOnly),
        Some("Das Ziel erlaubt nur das Hinzufügen."),
    );
    assert_eq!(
        run_recovery_action(&append_warn, Transport::Other, &[]),
        None
    );
    let detail = run_detail_error_info(&append_warn, Transport::Other, &[]);
    assert_eq!(detail.error_kind, Some(ErrorKind::AppendOnly));
    assert_eq!(detail.error_action, None);
}

#[test]
fn maintenance_run_blocks_schedule_only_on_host_key_or_cert_errors() {
    for blocking in [
        ErrorKind::HostKeyUnknown,
        ErrorKind::HostKeyChanged,
        ErrorKind::CertificateUntrusted,
    ] {
        let err_run = sample_run(RunStatus::Error, Some(1), Some(blocking), None);
        assert!(
            maintenance_run_blocks_schedule(&err_run, Transport::Sftp),
            "{blocking:?} must block maintenance"
        );
        let ok_run = sample_run(RunStatus::Ok, Some(0), Some(blocking), None);
        assert!(
            !maintenance_run_blocks_schedule(&ok_run, Transport::Sftp),
            "Ok run must not block maintenance"
        );
    }

    for non_blocking in [
        ErrorKind::DestinationUnreachable,
        ErrorKind::Locked,
        ErrorKind::WrongPassword,
        ErrorKind::Unknown,
    ] {
        let err_run = sample_run(RunStatus::Error, Some(1), Some(non_blocking), None);
        assert!(
            !maintenance_run_blocks_schedule(&err_run, Transport::Sftp),
            "{non_blocking:?} must not block maintenance"
        );
    }
}

#[test]
fn issue_735_maintenance_warning_and_legacy_restore_exit_codes() {
    use crate::model::RestoreStats;
    use time::macros::datetime;

    let clock = FakeClock::new(datetime!(2026-12-21 10:00:00 UTC));
    let dest_id = DestinationId::generate().expect("dest id");

    // 1. Maintenance Warning (forget-only failure) with Locked / WrongPassword exposes recovery action.
    let mut maint_locked = Run::new_maintenance(&clock, dest_id.clone()).expect("maint");
    maint_locked
        .finish_warning(&clock, Some(11), Some(ErrorKind::Locked))
        .expect("finish_warning");
    let detail_locked = run_detail_error_info(&maint_locked, Transport::Other, &[]);
    assert_eq!(detail_locked.error_kind, Some(ErrorKind::Locked));
    assert_eq!(
        detail_locked.error_action,
        Some(RecoveryAction::UnlockRepository)
    );

    let mut maint_pw = Run::new_maintenance(&clock, dest_id.clone()).expect("maint");
    maint_pw
        .finish_warning(&clock, Some(12), Some(ErrorKind::WrongPassword))
        .expect("finish_warning");
    let detail_pw = run_detail_error_info(&maint_pw, Transport::Other, &[]);
    assert_eq!(detail_pw.error_kind, Some(ErrorKind::WrongPassword));
    assert_eq!(
        detail_pw.error_action,
        Some(RecoveryAction::UpdateStoredPassword)
    );

    let mut maint_pw_legacy = Run::new_maintenance(&clock, dest_id.clone()).expect("maint");
    maint_pw_legacy
        .finish_warning(&clock, Some(12), None)
        .expect("finish_warning");
    let detail_pw_legacy = run_detail_error_info(&maint_pw_legacy, Transport::Other, &[]);
    assert_eq!(detail_pw_legacy.error_kind, Some(ErrorKind::WrongPassword));
    assert_eq!(
        detail_pw_legacy.error_action,
        Some(RecoveryAction::UpdateStoredPassword)
    );

    let mut maint_locked_legacy = Run::new_maintenance(&clock, dest_id.clone()).expect("maint");
    maint_locked_legacy
        .finish_warning(&clock, Some(11), None)
        .expect("finish_warning");
    let detail_locked_legacy = run_detail_error_info(&maint_locked_legacy, Transport::Other, &[]);
    assert_eq!(detail_locked_legacy.error_kind, Some(ErrorKind::Locked));
    assert_eq!(
        detail_locked_legacy.error_action,
        Some(RecoveryAction::UnlockRepository)
    );

    // 2. Legacy restore runs without error_kind fall back to exit_code classification.
    let mut legacy_locked = Run::new_restore(&clock, dest_id.clone(), None).expect("restore");
    legacy_locked
        .set_restore_stats(RestoreStats::default())
        .expect("stats");
    legacy_locked
        .finish_error(&clock, Some(11), None)
        .expect("finish_error");
    assert_eq!(
        restore_error_kind(&legacy_locked, &[]),
        Some(ErrorKind::Locked)
    );
    assert_eq!(
        restore_error_action(ErrorKind::Locked, legacy_locked.exit_code()),
        Some(RecoveryAction::UnlockRepository)
    );

    let mut legacy_pw = Run::new_restore(&clock, dest_id.clone(), None).expect("restore");
    legacy_pw
        .set_restore_stats(RestoreStats::default())
        .expect("stats");
    legacy_pw
        .finish_error(&clock, Some(12), None)
        .expect("finish_error");
    assert_eq!(
        restore_error_kind(&legacy_pw, &[]),
        Some(ErrorKind::WrongPassword)
    );
    assert_eq!(
        restore_error_action(ErrorKind::WrongPassword, legacy_pw.exit_code()),
        Some(RecoveryAction::UpdateStoredPassword)
    );

    let mut legacy_exit3 = Run::new_restore(&clock, dest_id, None).expect("restore");
    legacy_exit3
        .set_restore_stats(RestoreStats::default())
        .expect("stats");
    legacy_exit3
        .finish_error(&clock, Some(3), None)
        .expect("finish_error");
    assert_eq!(
        restore_error_kind(&legacy_exit3, &[]),
        Some(ErrorKind::Unknown)
    );
}
