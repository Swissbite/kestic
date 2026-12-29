// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::clock::FakeClock;
use crate::model::{DestinationId, RunConditions, Source, TimeOfDay};
use crate::schedule::scheduler::UnmetPrecondition;
use std::path::PathBuf;
use time::macros::datetime;

fn sample_backup(schedule: Schedule, on_battery_skip: bool) -> Backup {
    let mut b = Backup::new(
        "Docs",
        Source::folder(PathBuf::from("/tmp/docs")),
        DestinationId::generate().expect("dest"),
    )
    .expect("backup");
    b.schedule = schedule;
    b.run_conditions = RunConditions {
        require_ac_power: on_battery_skip,
        ..Default::default()
    };
    b
}

fn empty_eval() -> BackupScheduleEvaluation {
    BackupScheduleEvaluation {
        backup_id: crate::model::BackupId::generate().expect("bid"),
        due_slot: None,
        should_start_now: false,
        unmet_preconditions: Vec::new(),
        is_overdue: false,
        missed_slots_for_overdue: 0,
        is_paused: false,
        paused_since: None,
        paused_until: None,
        next_scheduled_at: None,
        in_backoff: false,
        backoff_exhausted_until_next_slot: false,
    }
}

/// AC-M7-511-5 (a): `resolve_backup_pending_summary` handles suppression on active/paused/error,
/// eval preconditions, queued fallback, interrupted recovery, and backoff retry timestamps.
#[test]
fn ac_511_5_resolve_backup_pending_summary_precedence() {
    let clock = FakeClock::new(datetime!(2026-12-01 10:00 UTC));
    let backup = sample_backup(Schedule::ManualOnly, true);
    let mut env = SystemEnvironment::desktop_connected();
    env.on_battery = true;
    let mut rs = BackupRuntimeState::default();
    let backoff_time = datetime!(2026-12-01 10:15 UTC);
    rs.backoff_until = Some(backoff_time);

    let mut eval = empty_eval();
    eval.unmet_preconditions = vec![UnmetPrecondition::Backoff];

    let suppressed = resolve_backup_pending_summary(&BackupPendingInput {
        backup: &backup,
        runtime_state: &rs,
        eval: &eval,
        source_available: true,
        destination_available: true,
        has_active_run: true,
        last_run: None,
        has_error: false,
        dest_busy: false,
        is_queued: true,
        system_env: &env,
    });
    assert!(suppressed.codes.is_empty());
    assert_eq!(suppressed.retry_at_unix, None);
    assert_eq!(
        suppressed.unmet_run_conditions,
        vec![PendingReasonCode::OnBattery]
    );

    let from_eval = resolve_backup_pending_summary(&BackupPendingInput {
        backup: &backup,
        runtime_state: &rs,
        eval: &eval,
        source_available: true,
        destination_available: true,
        has_active_run: false,
        last_run: None,
        has_error: false,
        dest_busy: false,
        is_queued: true,
        system_env: &env,
    });
    assert_eq!(from_eval.codes, vec![PendingReasonCode::Backoff]);
    assert_eq!(from_eval.retry_at_unix, Some(backoff_time.unix_timestamp()));

    eval.unmet_preconditions.clear();
    let queued = resolve_backup_pending_summary(&BackupPendingInput {
        backup: &backup,
        runtime_state: &rs,
        eval: &eval,
        source_available: true,
        destination_available: true,
        has_active_run: false,
        last_run: None,
        has_error: false,
        dest_busy: false,
        is_queued: true,
        system_env: &env,
    });
    assert_eq!(queued.codes, vec![PendingReasonCode::Queue]);

    let mut interrupted = Run::new_backup(&clock, &backup).expect("run");
    interrupted
        .finish_interrupted(&clock, None, None)
        .expect("interrupted");
    let recovered = resolve_backup_pending_summary(&BackupPendingInput {
        backup: &backup,
        runtime_state: &rs,
        eval: &eval,
        source_available: true,
        destination_available: false,
        has_active_run: false,
        last_run: Some(&interrupted),
        has_error: false,
        dest_busy: false,
        is_queued: false,
        system_env: &env,
    });
    assert_eq!(
        recovered.codes,
        vec![
            PendingReasonCode::DestinationUnreachable,
            PendingReasonCode::OnBattery
        ]
    );
}

/// AC-M7-511-5 (a): `maintenance_pending_code` follows exact priority order.
#[test]
fn ac_511_5_maintenance_pending_code_priority() {
    let mut need = DestinationMaintenanceNeed {
        destination_id: DestinationId::generate().expect("id"),
        has_pending_forget: false,
        prune_due: false,
        check_due: false,
        next_prune_at: None,
        next_check_at: None,
        in_backoff: true,
        due_now: false,
    };
    let mut env = SystemEnvironment::desktop_connected();
    env.on_battery = true;
    env.network_metered = true;
    assert_eq!(maintenance_pending_code(&need, false, true, &env), None);

    need.prune_due = true;
    assert_eq!(
        maintenance_pending_code(&need, false, true, &env),
        Some(PendingReasonCode::DestinationUnreachable)
    );
    assert_eq!(
        maintenance_pending_code(&need, true, true, &env),
        Some(PendingReasonCode::OnBattery)
    );
    env.on_battery = false;
    assert_eq!(
        maintenance_pending_code(&need, true, true, &env),
        Some(PendingReasonCode::Metered)
    );
    env.network_metered = false;
    assert_eq!(
        maintenance_pending_code(&need, true, true, &env),
        Some(PendingReasonCode::Queue)
    );
    assert_eq!(
        maintenance_pending_code(&need, true, false, &env),
        Some(PendingReasonCode::Backoff)
    );
    need.due_now = true;
    assert_eq!(maintenance_pending_code(&need, true, false, &env), None);
}

/// AC-M7-511-5 (a): `collect_overall_counts` aggregates warnings, waiting, active, paused, and
/// manual flags from backup summaries.
#[test]
fn ac_511_5_collect_overall_counts() {
    let clock = FakeClock::new(datetime!(2026-12-01 10:00 UTC));
    let pending_run = Run::new_pending_restore(
        &clock,
        DestinationId::generate().expect("d"),
        None,
        crate::model::PendingReason::Queued,
    )
    .expect("r");
    let mut warn_run =
        Run::new_meta(&clock, DestinationId::generate().expect("d"), None).expect("r");
    warn_run
        .finish_warning(&clock, Some(3), None)
        .expect("warn");

    let manual = Schedule::ManualOnly;
    let daily = Schedule::Daily {
        time: TimeOfDay::new(2, 0).expect("time"),
    };
    let summaries = vec![
        BackupStatusSummary {
            has_error: false,
            is_overdue: false,
            is_paused: false,
            last_snapshot_missing: false,
            pending_primary_code: None,
            active_run: None,
            last_run: Some(&pending_run),
            schedule: &manual,
        },
        BackupStatusSummary {
            has_error: false,
            is_overdue: false,
            is_paused: true,
            last_snapshot_missing: true,
            pending_primary_code: None,
            active_run: None,
            last_run: Some(&warn_run),
            schedule: &daily,
        },
    ];
    let counts = collect_overall_counts(&summaries, 1, 0, false);
    assert_eq!(counts.destination_problems, 0);
    assert_eq!(counts.warning_count, 1);
    assert_eq!(counts.waiting_count, 1);
    assert_eq!(counts.running_count, 1);
    assert!(counts.any_paused);
    assert!(!counts.all_paused);
    assert!(!counts.all_manual);

    let with_dest_problems = collect_overall_counts(&summaries, 1, 2, false);
    assert_eq!(with_dest_problems.destination_problems, 2);
}

/// AC-M7-511-5 (a): `select_worst_overall_kind` follows the documented severity precedence ladder.
#[test]
fn ac_511_5_select_worst_overall_kind_precedence() {
    let base = OverallStatusCounts {
        failed_count: 0,
        overdue_count: 0,
        destination_problems: 0,
        warning_count: 0,
        running_count: 0,
        waiting_count: 0,
        global_paused: false,
        any_paused: false,
        all_paused: false,
        has_interrupted: false,
        has_cancelled: false,
        has_never_run: false,
        all_manual: false,
    };
    let cases = [
        (true, true, base, OverallStatusKind::Blocked),
        (
            false,
            false,
            OverallStatusCounts {
                failed_count: 1,
                overdue_count: 1,
                ..base
            },
            OverallStatusKind::Error,
        ),
        (
            false,
            false,
            OverallStatusCounts {
                overdue_count: 1,
                warning_count: 1,
                ..base
            },
            OverallStatusKind::Overdue,
        ),
        (
            false,
            false,
            OverallStatusCounts {
                warning_count: 1,
                running_count: 1,
                ..base
            },
            OverallStatusKind::Warning,
        ),
        (
            false,
            false,
            OverallStatusCounts {
                running_count: 1,
                waiting_count: 1,
                ..base
            },
            OverallStatusKind::Running,
        ),
        (
            false,
            false,
            OverallStatusCounts {
                waiting_count: 1,
                all_paused: true,
                ..base
            },
            OverallStatusKind::Pending,
        ),
        (
            false,
            false,
            OverallStatusCounts {
                all_paused: true,
                has_interrupted: true,
                ..base
            },
            OverallStatusKind::Paused,
        ),
        (
            false,
            false,
            OverallStatusCounts {
                has_interrupted: true,
                has_cancelled: true,
                ..base
            },
            OverallStatusKind::Interrupted,
        ),
        (
            false,
            false,
            OverallStatusCounts {
                has_cancelled: true,
                has_never_run: true,
                ..base
            },
            OverallStatusKind::Cancelled,
        ),
        (false, true, base, OverallStatusKind::NeverRun),
        (
            false,
            false,
            OverallStatusCounts {
                all_manual: true,
                ..base
            },
            OverallStatusKind::ManualOnly,
        ),
        (false, false, base, OverallStatusKind::Ok),
    ];
    for (blocked, no_backups, counts, expected) in cases {
        assert_eq!(
            select_worst_overall_kind(blocked, no_backups, &counts),
            expected
        );
    }
}

/// AC-M19-875-1, AC-M19-875-2, AC-M19-875-3: `destination_problems > 0` maps to
/// `OverallStatusKind::Warning` strictly between `Overdue` and `Warning`/`Running`/`ManualOnly`/
/// `Ok`/`NeverRun` (including `no_backups = true`).
#[test]
fn ac_m19_875_destination_problems_overall_kind_precedence() {
    let base = OverallStatusCounts {
        failed_count: 0,
        overdue_count: 0,
        destination_problems: 0,
        warning_count: 0,
        running_count: 0,
        waiting_count: 0,
        global_paused: false,
        any_paused: false,
        all_paused: false,
        has_interrupted: false,
        has_cancelled: false,
        has_never_run: false,
        all_manual: false,
    };

    // AC-M19-875-1: destination problem overrides Ok, ManualOnly, Running, Pending, Paused,
    // Interrupted, Cancelled, NeverRun, and no_backups.
    let overrides_cases = [
        (false, base, "ok"),
        (
            false,
            OverallStatusCounts {
                all_manual: true,
                ..base
            },
            "manual_only",
        ),
        (
            false,
            OverallStatusCounts {
                running_count: 1,
                ..base
            },
            "running",
        ),
        (
            false,
            OverallStatusCounts {
                waiting_count: 1,
                ..base
            },
            "pending",
        ),
        (
            false,
            OverallStatusCounts {
                all_paused: true,
                ..base
            },
            "paused",
        ),
        (
            false,
            OverallStatusCounts {
                has_interrupted: true,
                ..base
            },
            "interrupted",
        ),
        (
            false,
            OverallStatusCounts {
                has_cancelled: true,
                ..base
            },
            "cancelled",
        ),
        (
            false,
            OverallStatusCounts {
                has_never_run: true,
                ..base
            },
            "never_run",
        ),
        (true, base, "no_backups"),
    ];
    for (no_backups, counts, label) in overrides_cases {
        let with_problem = OverallStatusCounts {
            destination_problems: 1,
            ..counts
        };
        assert_eq!(
            select_worst_overall_kind(false, no_backups, &with_problem),
            OverallStatusKind::Warning,
            "AC-M19-875-1: destination problem must map to Warning over {label}"
        );
    }

    // AC-M19-875-2: Blocked, Error, and Overdue take precedence over destination problems.
    let with_dest = OverallStatusCounts {
        destination_problems: 1,
        ..base
    };
    assert_eq!(
        select_worst_overall_kind(true, false, &with_dest),
        OverallStatusKind::Blocked,
        "AC-M19-875-2: Blocked overrides destination_problems"
    );
    assert_eq!(
        select_worst_overall_kind(
            false,
            false,
            &OverallStatusCounts {
                failed_count: 1,
                ..with_dest
            }
        ),
        OverallStatusKind::Error,
        "AC-M19-875-2: Error overrides destination_problems"
    );
    assert_eq!(
        select_worst_overall_kind(
            false,
            false,
            &OverallStatusCounts {
                overdue_count: 1,
                ..with_dest
            }
        ),
        OverallStatusKind::Overdue,
        "AC-M19-875-2: Overdue overrides destination_problems"
    );

    // AC-M19-875-3: zero destination problems leaves Ok and ManualOnly unchanged.
    assert_eq!(
        select_worst_overall_kind(false, false, &base),
        OverallStatusKind::Ok,
        "AC-M19-875-3: no problem stays Ok"
    );
    assert_eq!(
        select_worst_overall_kind(
            false,
            false,
            &OverallStatusCounts {
                all_manual: true,
                ..base
            }
        ),
        OverallStatusKind::ManualOnly,
        "AC-M19-875-3: no problem stays ManualOnly"
    );
}
