// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[test]
fn invalid_time_of_day_resolves_to_no_slot() {
    let date = Date::new(2026, 12, 1).expect("valid date");
    let tz = TimeZone::UTC;
    assert!(resolve_local_slot(date, 23, 59, &tz).is_some());
    assert_eq!(resolve_local_slot(date, 24, 0, &tz), None);
    assert_eq!(resolve_local_slot(date, 12, 60, &tz), None);
    assert_eq!(resolve_local_slot(date, 200, 0, &tz), None);
}

#[test]
fn ac_m7_211_1_every_n_hours_validation_slots_and_dst() {
    use crate::schedule::EVERY_N_HOURS_RANGE;

    // (a) validate() rejects 0 and >= 24, accepts 1..=23.
    assert!(
        Schedule::EveryNHours { interval_hours: 0 }
            .validate()
            .is_err(),
        "(a) 0 refused"
    );
    assert!(
        Schedule::EveryNHours { interval_hours: 24 }
            .validate()
            .is_err(),
        "(a) 24 refused"
    );
    assert!(
        Schedule::EveryNHours { interval_hours: 1 }
            .validate()
            .is_ok(),
        "(a) 1 allowed"
    );
    assert!(
        Schedule::EveryNHours { interval_hours: 23 }
            .validate()
            .is_ok(),
        "(a) 23 allowed"
    );
    assert_eq!(
        (*EVERY_N_HOURS_RANGE.start(), *EVERY_N_HOURS_RANGE.end()),
        (1, 23),
        "(a) range"
    );

    // (b) backup_slots_between & next_backup_slots emit slots every interval_hours hours.
    let tz = TimezoneSpec::Named("Europe/Zurich".to_string());
    let sched_4h = Schedule::EveryNHours { interval_hours: 4 };
    let start = OffsetDateTime::from_unix_timestamp(1_796_083_200).expect("valid"); // 2026-12-01 00:00:00Z
    let end = start + time::Duration::hours(12);
    let slots = backup_slots_between(&sched_4h, start, end, &tz);
    assert_eq!(
        slots,
        vec![
            start + time::Duration::hours(4),
            start + time::Duration::hours(8),
            start + time::Duration::hours(12),
        ],
        "(b) 4h slots"
    );
    let next = next_backup_slots(&sched_4h, start, 3, &tz);
    assert_eq!(next, slots, "(b) next_backup_slots matches");

    // (c) DST spring-forward (Europe/Zurich 2027-03-28 02:00 -> 03:00) and fall-back (2026-10-25 03:00 -> 02:00).
    let sched_1h = Schedule::EveryNHours { interval_hours: 1 };
    // Spring forward: 2027-03-28 00:30+01:00 (2027-03-27 23:30Z) to 04:30+02:00 (2027-03-28 02:30Z) -> 3 real hours -> 3 slots: 00Z, 01Z, 02Z
    let spring_from = time::macros::datetime!(2027-03-27 23:30:00 UTC);
    let spring_to = time::macros::datetime!(2027-03-28 02:30:00 UTC);
    let spring_slots = backup_slots_between(&sched_1h, spring_from, spring_to, &tz);
    assert_eq!(
        spring_slots.len(),
        3,
        "(c) spring-forward has 3 hourly slots without skip"
    );
    for pair in spring_slots.windows(2) {
        assert_eq!(
            pair[1] - pair[0],
            time::Duration::hours(1),
            "(c) spring-forward spacing"
        );
    }

    // Fall back: 2026-10-24 23:30Z (01:30+02) to 2026-10-25 02:30Z (03:30+01) -> 3 real hours -> 3 slots: 00Z, 01Z, 02Z
    let fall_from = time::macros::datetime!(2026-10-24 23:30:00 UTC);
    let fall_to = time::macros::datetime!(2026-10-25 02:30:00 UTC);
    let fall_slots = backup_slots_between(&sched_1h, fall_from, fall_to, &tz);
    assert_eq!(
        fall_slots.len(),
        3,
        "(c) fall-back has 3 hourly slots without duplicate or skip"
    );
    for pair in fall_slots.windows(2) {
        assert_eq!(
            pair[1] - pair[0],
            time::Duration::hours(1),
            "(c) fall-back spacing"
        );
    }
}

#[test]
fn ac_m7_211_2_every_n_hours_catchup_overdue_and_anchor() {
    let tz = TimezoneSpec::Named("Europe/Zurich".to_string());
    let sched_1h = Schedule::EveryNHours { interval_hours: 1 };
    let last_ok = time::macros::datetime!(2026-12-01 10:00:00 UTC);
    let now_5h = time::macros::datetime!(2026-12-01 15:05:00 UTC);

    // (a) Missed 5 slots -> at most ONE catch-up slot (the latest: 15:00Z).
    let due = catchup_due_slot(&sched_1h, Some(last_ok), None, None, now_5h, &tz);
    assert_eq!(
        due,
        Some(time::macros::datetime!(2026-12-01 15:00:00 UTC)),
        "(a) single latest catch-up slot"
    );

    // (b) Overdue threshold scales with interval_hours (4h * 2 = 8h).
    let mut backup = Backup::new(
        "hourly",
        crate::model::Source::folder("/tmp/src"),
        DestinationId::generate().expect("id"),
    )
    .expect("backup");
    backup.schedule = Schedule::EveryNHours { interval_hours: 4 };
    backup.overdue_threshold = Some(2);
    let rs = BackupRuntimeState::default();
    let env = SystemEnvironment::desktop_connected();
    let t0 = time::macros::datetime!(2026-12-01 00:00:00 UTC);
    // After 1 missed slot (04:00Z, checked at 04:05Z): not overdue yet.
    let eval_1 = evaluate_backup_schedule(
        &BackupScheduleEvalInput {
            backup: &backup,
            runtime_state: &rs,
            last_success_at: Some(t0),
            overdue_anchor_at: None,
            global_pause: None,
            global_overdue_threshold: 2,
            source_available: true,
            destination_reachable: true,
            destination_busy: false,
            has_permanent_error: false,
            missing_last_snapshot: None,
            destination_is_removable: false,
            on_connect_armed_at: None,
        },
        &env,
        t0 + time::Duration::hours(4) + time::Duration::minutes(5),
        &tz,
    );
    assert_eq!(eval_1.missed_slots_for_overdue, 1, "(b) 1 missed 4h slot");
    assert!(!eval_1.is_overdue, "(b) not overdue after 1 missed slot");

    // After 2 missed slots (08:00Z, checked at 08:05Z): overdue.
    let eval_2 = evaluate_backup_schedule(
        &BackupScheduleEvalInput {
            backup: &backup,
            runtime_state: &rs,
            last_success_at: Some(t0),
            overdue_anchor_at: None,
            global_pause: None,
            global_overdue_threshold: 2,
            source_available: true,
            destination_reachable: true,
            destination_busy: false,
            has_permanent_error: false,
            missing_last_snapshot: None,
            destination_is_removable: false,
            on_connect_armed_at: None,
        },
        &env,
        t0 + time::Duration::hours(8) + time::Duration::minutes(5),
        &tz,
    );
    assert_eq!(eval_2.missed_slots_for_overdue, 2, "(b) 2 missed 4h slots");
    assert!(eval_2.is_overdue, "(b) overdue after 2 missed 4h slots");

    // (c) Changing schedule anchors at now so past slots are not caught up.
    let mut rs_anchored = BackupRuntimeState::default();
    let changed_at = time::macros::datetime!(2026-12-01 15:30:00 UTC);
    anchor_backup_schedule_at(&mut rs_anchored, changed_at);
    let due_after_change = catchup_due_slot(
        &sched_1h,
        Some(last_ok),
        None,
        rs_anchored.baseline_at,
        changed_at,
        &tz,
    );
    assert_eq!(
        due_after_change, None,
        "(c) no immediate catch-up after schedule change"
    );
}

#[test]
fn maintenance_with_permanent_error_is_not_due_now() {
    let mut dest = Destination::new(
        "NAS",
        crate::model::DestinationKind::Local {
            path: "/tmp/kestic-maint-perm-err".into(),
        },
    )
    .expect("dest");
    dest.maintenance.prune = MaintenanceEntrySchedule::Daily {
        time: crate::model::TimeOfDay::new(12, 0).expect("time"),
    };
    let state = DestinationMaintenanceState {
        baseline_at: Some(time::macros::datetime!(2026-12-01 10:00:00 UTC)),
        ..DestinationMaintenanceState::default()
    };
    let env = SystemEnvironment::desktop_connected();
    let tz = TimezoneSpec::Named("UTC".to_string());
    let now = time::macros::datetime!(2026-12-01 12:30:00 UTC);

    let ok_need = evaluate_destination_maintenance(
        &DestinationMaintenanceEvalInput {
            destination: &dest,
            state: &state,
            has_pending_forget: false,
            global_pause: None,
            destination_busy: false,
            destination_reachable: true,
            has_permanent_error: false,
        },
        &env,
        now,
        &tz,
    );
    assert!(ok_need.prune_due);
    assert!(ok_need.due_now);

    let blocked_need = evaluate_destination_maintenance(
        &DestinationMaintenanceEvalInput {
            destination: &dest,
            state: &state,
            has_pending_forget: false,
            global_pause: None,
            destination_busy: false,
            destination_reachable: true,
            has_permanent_error: true,
        },
        &env,
        now,
        &tz,
    );
    assert!(blocked_need.prune_due);
    assert!(!blocked_need.due_now);
}

/// AC-M9-706-3 (a) & AC-M9-706-4 (a): disconnected removable destinations never become overdue,
/// and `OnConnect` backups only become due when `on_connect_armed_at` is set.
#[test]
fn ac_m9_706_3_disconnected_removable_stays_calm_and_on_connect_arms() {
    use crate::model::Source;

    let tz = TimezoneSpec::Named("UTC".to_string());
    let env = SystemEnvironment::desktop_connected();
    let rs = BackupRuntimeState::default();
    let t0 = time::macros::datetime!(2026-12-01 12:00:00 UTC);

    let mut daily_usb = Backup::new(
        "USB Daily",
        Source::folder("/home/alice/docs"),
        DestinationId::generate().expect("id"),
    )
    .expect("backup");
    daily_usb.schedule = Schedule::Daily {
        time: crate::model::TimeOfDay::NOON,
    };

    // 4 missed daily slots while disconnected: must stay calm (not overdue).
    let unplugged_eval = evaluate_backup_schedule(
        &BackupScheduleEvalInput {
            backup: &daily_usb,
            runtime_state: &rs,
            last_success_at: Some(t0),
            overdue_anchor_at: None,
            global_pause: None,
            global_overdue_threshold: 2,
            source_available: true,
            destination_reachable: false,
            destination_busy: false,
            has_permanent_error: false,
            missing_last_snapshot: None,
            destination_is_removable: true,
            on_connect_armed_at: None,
        },
        &env,
        t0 + time::Duration::days(4) + time::Duration::minutes(5),
        &tz,
    );
    assert_eq!(unplugged_eval.missed_slots_for_overdue, 0);
    assert!(!unplugged_eval.is_overdue);

    // OnConnect only becomes due when armed.
    let mut on_connect = daily_usb;
    on_connect.schedule = Schedule::OnConnect {
        min_interval_hours: 24,
    };
    let disarmed = evaluate_backup_schedule(
        &BackupScheduleEvalInput {
            backup: &on_connect,
            runtime_state: &rs,
            last_success_at: Some(t0),
            overdue_anchor_at: None,
            global_pause: None,
            global_overdue_threshold: 2,
            source_available: true,
            destination_reachable: true,
            destination_busy: false,
            has_permanent_error: false,
            missing_last_snapshot: None,
            destination_is_removable: true,
            on_connect_armed_at: None,
        },
        &env,
        t0 + time::Duration::days(2),
        &tz,
    );
    assert_eq!(disarmed.due_slot, None);
    assert!(!disarmed.should_start_now);
    assert!(!disarmed.is_overdue);

    let armed = evaluate_backup_schedule(
        &BackupScheduleEvalInput {
            backup: &on_connect,
            runtime_state: &rs,
            last_success_at: Some(t0),
            overdue_anchor_at: None,
            global_pause: None,
            global_overdue_threshold: 2,
            source_available: true,
            destination_reachable: true,
            destination_busy: false,
            has_permanent_error: false,
            missing_last_snapshot: None,
            destination_is_removable: true,
            on_connect_armed_at: Some(t0 + time::Duration::days(2)),
        },
        &env,
        t0 + time::Duration::days(2),
        &tz,
    );
    assert!(armed.due_slot.is_some());
    assert!(armed.should_start_now);
    assert!(!armed.is_overdue);

    // AC-M9-706-4 (b): paused or permanent-error OnConnect backups never start even when armed.
    let paused_rs = BackupRuntimeState {
        pause: Some(PauseState {
            paused_since: t0,
            paused_until: None,
        }),
        ..BackupRuntimeState::default()
    };
    let paused_armed = evaluate_backup_schedule(
        &BackupScheduleEvalInput {
            backup: &on_connect,
            runtime_state: &paused_rs,
            last_success_at: Some(t0),
            overdue_anchor_at: None,
            global_pause: None,
            global_overdue_threshold: 2,
            source_available: true,
            destination_reachable: true,
            destination_busy: false,
            has_permanent_error: false,
            missing_last_snapshot: None,
            destination_is_removable: true,
            on_connect_armed_at: Some(t0 + time::Duration::days(2)),
        },
        &env,
        t0 + time::Duration::days(2),
        &tz,
    );
    assert!(paused_armed.is_paused);
    assert!(!paused_armed.should_start_now);

    let perm_err_armed = evaluate_backup_schedule(
        &BackupScheduleEvalInput {
            backup: &on_connect,
            runtime_state: &rs,
            last_success_at: Some(t0),
            overdue_anchor_at: None,
            global_pause: None,
            global_overdue_threshold: 2,
            source_available: true,
            destination_reachable: true,
            destination_busy: false,
            has_permanent_error: true,
            missing_last_snapshot: None,
            destination_is_removable: true,
            on_connect_armed_at: Some(t0 + time::Duration::days(2)),
        },
        &env,
        t0 + time::Duration::days(2),
        &tz,
    );
    assert!(!perm_err_armed.should_start_now);
}

/// AC-M9-706-4 & AC-M3-04-4: an armed `OnConnect` backup uses its stable `armed_at` timestamp as
/// `due_slot`, so `armed_at <= last_failure_at` preserves `in_backoff` (preventing 1s tight loops)
/// and `backoff_exhausted_until_next_slot`.
#[test]
fn ac_m9_706_4_on_connect_due_slot_preserves_backoff_and_exhaustion() {
    use crate::model::Source;

    let tz = TimezoneSpec::Named("UTC".to_string());
    let env = SystemEnvironment::desktop_connected();
    let t0 = time::macros::datetime!(2026-12-01 12:00:00 UTC);

    let mut on_connect = Backup::new(
        "USB OnConnect",
        Source::folder("/home/alice/docs"),
        DestinationId::generate().expect("id"),
    )
    .expect("backup");
    on_connect.schedule = Schedule::OnConnect {
        min_interval_hours: 24,
    };

    let mut rs = BackupRuntimeState::default();
    record_backup_backoff_failure(
        &mut rs,
        t0 + time::Duration::seconds(1),
        Some(BackoffKind::Lock),
    );
    assert_eq!(rs.backoff_attempt, 1);

    // At T0 + 2s (< backoff_until = T0 + 1s + 5m), backoff must hold (no tight loop).
    let during_backoff = evaluate_backup_schedule(
        &BackupScheduleEvalInput {
            backup: &on_connect,
            runtime_state: &rs,
            last_success_at: None,
            overdue_anchor_at: None,
            global_pause: None,
            global_overdue_threshold: 2,
            source_available: true,
            destination_reachable: true,
            destination_busy: false,
            has_permanent_error: false,
            missing_last_snapshot: None,
            destination_is_removable: true,
            on_connect_armed_at: Some(t0),
        },
        &env,
        t0 + time::Duration::seconds(2),
        &tz,
    );
    assert_eq!(during_backoff.due_slot, Some(t0));
    assert!(
        during_backoff.in_backoff,
        "armed_at <= last_failure_at must keep in_backoff"
    );
    assert!(
        !during_backoff.should_start_now,
        "must not retry before backoff_until"
    );
    assert_eq!(
        during_backoff.unmet_preconditions,
        vec![UnmetPrecondition::Backoff]
    );

    // At T0 + 5m + 1s (== backoff_until), retry must be allowed.
    let retry_due = evaluate_backup_schedule(
        &BackupScheduleEvalInput {
            backup: &on_connect,
            runtime_state: &rs,
            last_success_at: None,
            overdue_anchor_at: None,
            global_pause: None,
            global_overdue_threshold: 2,
            source_available: true,
            destination_reachable: true,
            destination_busy: false,
            has_permanent_error: false,
            missing_last_snapshot: None,
            destination_is_removable: true,
            on_connect_armed_at: Some(t0),
        },
        &env,
        t0 + time::Duration::minutes(5) + time::Duration::seconds(1),
        &tz,
    );
    assert!(!retry_due.in_backoff);
    assert!(retry_due.should_start_now);

    // Exhausted (4th failure): backoff_exhausted_until_next_slot must stay true.
    record_backup_backoff_failure(
        &mut rs,
        t0 + time::Duration::minutes(6),
        Some(BackoffKind::Lock),
    );
    record_backup_backoff_failure(
        &mut rs,
        t0 + time::Duration::minutes(21),
        Some(BackoffKind::Lock),
    );
    record_backup_backoff_failure(
        &mut rs,
        t0 + time::Duration::minutes(81),
        Some(BackoffKind::Lock),
    );
    assert_eq!(rs.backoff_until, None);
    let exhausted = evaluate_backup_schedule(
        &BackupScheduleEvalInput {
            backup: &on_connect,
            runtime_state: &rs,
            last_success_at: None,
            overdue_anchor_at: None,
            global_pause: None,
            global_overdue_threshold: 2,
            source_available: true,
            destination_reachable: true,
            destination_busy: false,
            has_permanent_error: false,
            missing_last_snapshot: None,
            destination_is_removable: true,
            on_connect_armed_at: Some(t0),
        },
        &env,
        t0 + time::Duration::minutes(82),
        &tz,
    );
    assert!(exhausted.backoff_exhausted_until_next_slot);
    assert!(!exhausted.should_start_now);
}

fn zurich_tz() -> TimezoneSpec {
    TimezoneSpec::Named("Europe/Zurich".to_string())
}

fn zdt_at(year: i16, month: i8, day: i8, hour: u8, minute: u8) -> OffsetDateTime {
    let date = Date::new(year, month, day).expect("valid date");
    resolve_local_slot(date, hour, minute, &zurich_tz().resolve()).expect("unique Zurich time")
}

fn anchor_destination(maintenance: MaintenanceSchedule) -> Destination {
    let mut dest = Destination::new(
        "NAS",
        crate::model::DestinationKind::Local {
            path: "/tmp/kestic-anchor-test-dest".into(),
        },
    )
    .expect("dest");
    dest.maintenance = maintenance;
    dest
}

fn anchor_maintenance_at(
    dest: &Destination,
    state: &DestinationMaintenanceState,
    now: OffsetDateTime,
) -> DestinationMaintenanceNeed {
    evaluate_destination_maintenance(
        &DestinationMaintenanceEvalInput {
            destination: dest,
            state,
            has_pending_forget: false,
            global_pause: None,
            destination_busy: false,
            destination_reachable: true,
            has_permanent_error: false,
        },
        &SystemEnvironment::desktop_connected(),
        now,
        &zurich_tz(),
    )
}

fn anchor_backup_with(schedule: Schedule) -> Backup {
    let dest = anchor_destination(MaintenanceSchedule::default());
    let mut backup = Backup::new(
        "Documents",
        crate::model::Source::folder("/tmp/kestic-anchor-test-src"),
        dest.id,
    )
    .expect("backup");
    backup.schedule = schedule;
    backup
}

fn anchor_backup_at(
    backup: &Backup,
    rs: &BackupRuntimeState,
    last_success_at: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> BackupScheduleEvaluation {
    evaluate_backup_schedule(
        &BackupScheduleEvalInput {
            backup,
            runtime_state: rs,
            last_success_at,
            overdue_anchor_at: rs.overdue_anchor_at,
            global_pause: None,
            global_overdue_threshold: 2,
            source_available: true,
            destination_reachable: true,
            destination_busy: false,
            has_permanent_error: false,
            missing_last_snapshot: None,
            destination_is_removable: false,
            on_connect_armed_at: None,
        },
        &SystemEnvironment::desktop_connected(),
        now,
        &zurich_tz(),
    )
}

fn anchor_daily(hour: u8, minute: u8) -> MaintenanceEntrySchedule {
    MaintenanceEntrySchedule::Daily {
        time: crate::schedule::TimeOfDay::new(hour, minute).expect("valid time"),
    }
}

/// AC-M3-01-8 (a), (b): a destination registered the day before has never run `check`; at 16:31
/// «Verify: daily 16:32» is saved. Without the anchor the slot of the day before would count as
/// missed (counter-check); with it there is (a) no maintenance at 16:31 and (b) the first
/// `check` is due at 16:32.
#[test]
fn ac_m3_01_8_a_b_new_check_schedule_first_runs_at_its_slot() {
    let registered = zdt_at(2026, 11, 20, 10, 0);
    let saved = zdt_at(2026, 11, 21, 16, 31);
    let old = MaintenanceSchedule::default();
    let new = MaintenanceSchedule {
        check: anchor_daily(16, 32),
        ..MaintenanceSchedule::default()
    };
    let dest = anchor_destination(new.clone());
    let mut state = DestinationMaintenanceState {
        baseline_at: Some(registered),
        ..DestinationMaintenanceState::default()
    };
    assert!(
        anchor_maintenance_at(&dest, &state, saved).check_due,
        "counter-check: without the anchor yesterday's slot would be caught up"
    );

    anchor_changed_maintenance_schedules(&mut state, &old, &new, saved);
    let at_save = anchor_maintenance_at(&dest, &state, saved);
    assert!(!at_save.due_now, "(a) no maintenance at 16:31");
    let at_slot = anchor_maintenance_at(&dest, &state, zdt_at(2026, 11, 21, 16, 32));
    assert!(at_slot.check_due, "(b) first check due at 16:32");
}

/// AC-M3-01-8 (c), (d), (e): a backup «daily 12:00» that last succeeded yesterday 12:00 is
/// changed to «daily 14:00» today at 15:00. Without the anchor today's 14:00 would be caught up at
/// once and tomorrow would be overdue (counter-checks); with it (c) nothing starts at 15:00,
/// (d) the next run is due tomorrow at 14:00 and (e) the overdue count starts at the change, so
/// tomorrow's slot is the only missed one and the backup is not overdue.
#[test]
fn ac_m3_01_8_c_d_e_changed_backup_schedule_does_not_catch_up_at_once() {
    let last_success = zdt_at(2026, 11, 20, 12, 0);
    let changed = zdt_at(2026, 11, 21, 15, 0);
    let backup = anchor_backup_with(Schedule::Daily {
        time: crate::schedule::TimeOfDay::new(14, 0).expect("valid time"),
    });
    let mut rs = BackupRuntimeState {
        baseline_at: Some(zdt_at(2026, 11, 1, 9, 0)),
        ..BackupRuntimeState::default()
    };
    assert!(
        anchor_backup_at(&backup, &rs, Some(last_success), changed).should_start_now,
        "counter-check: without the anchor today's 14:00 would be caught up"
    );
    let tomorrow_1400 = zdt_at(2026, 11, 22, 14, 0);
    assert!(
        anchor_backup_at(&backup, &rs, Some(last_success), tomorrow_1400).is_overdue,
        "counter-check: without the anchor tomorrow would be overdue"
    );

    anchor_backup_schedule_at(&mut rs, changed);
    assert!(
        !anchor_backup_at(&backup, &rs, Some(last_success), changed).should_start_now,
        "(c) nothing starts at 15:00"
    );
    let tomorrow = anchor_backup_at(&backup, &rs, Some(last_success), tomorrow_1400);
    assert_eq!(
        tomorrow.due_slot,
        Some(tomorrow_1400),
        "(d) next run tomorrow at 14:00"
    );
    assert_eq!(
        tomorrow.missed_slots_for_overdue, 1,
        "(e) overdue count starts at the change"
    );
}

/// AC-M3-01-8 (f), (g): switching a backup from «manual only» to «daily 12:00» at 15:00 still
/// counts from the switch: (f) nothing starts at 15:00 and (g) the first run is due tomorrow at
/// 12:00.
#[test]
fn ac_m3_01_8_f_g_switch_from_manual_only_counts_from_the_switch() {
    let switched = zdt_at(2026, 11, 21, 15, 0);
    let backup = anchor_backup_with(Schedule::Daily {
        time: crate::schedule::TimeOfDay::new(12, 0).expect("valid time"),
    });
    let mut rs = BackupRuntimeState::default();
    anchor_backup_schedule_at(&mut rs, switched);
    assert!(
        !anchor_backup_at(&backup, &rs, None, switched).should_start_now,
        "(f) nothing starts at 15:00"
    );
    let tomorrow = anchor_backup_at(&backup, &rs, None, zdt_at(2026, 11, 22, 12, 0));
    assert_eq!(
        tomorrow.due_slot,
        Some(zdt_at(2026, 11, 22, 12, 0)),
        "(g) first run tomorrow at 12:00"
    );
}

/// AC-M3-01-8 (h): only the verify schedule changes on Monday 10:00 while Sunday's clean-up slot
/// was missed: the clean-up schedule keeps its anchor and still catches up its missed slot, while
/// the changed verify schedule is not due.
#[test]
fn ac_m3_01_8_h_unchanged_schedule_keeps_its_anchor() {
    let last_prune = zdt_at(2026, 11, 15, 12, 0);
    let changed = zdt_at(2026, 11, 23, 10, 0);
    let old = MaintenanceSchedule::default();
    let new = MaintenanceSchedule {
        check: anchor_daily(9, 0),
        ..MaintenanceSchedule::default()
    };
    let dest = anchor_destination(new.clone());
    let mut state = DestinationMaintenanceState {
        baseline_at: Some(zdt_at(2026, 11, 1, 9, 0)),
        last_prune_at: Some(last_prune),
        ..DestinationMaintenanceState::default()
    };
    anchor_changed_maintenance_schedules(&mut state, &old, &new, changed);
    let need = anchor_maintenance_at(&dest, &state, changed);
    assert!(need.prune_due, "(h) missed clean-up slot still caught up");
    assert!(!need.check_due, "changed verify schedule not due");
}

#[test]
fn issue_804_backup_backoff_stays_active_when_due_slot_is_none() {
    let now = zdt_at(2026, 11, 23, 10, 0);
    let backup = anchor_backup_with(Schedule::ManualOnly);
    let rs = BackupRuntimeState {
        backoff_attempt: 1,
        backoff_until: Some(now + time::Duration::minutes(5)),
        last_failure_at: Some(now - time::Duration::minutes(1)),
        ..BackupRuntimeState::default()
    };
    let eval = anchor_backup_at(&backup, &rs, None, now);
    assert_eq!(eval.due_slot, None);
    assert!(
        eval.in_backoff,
        "manual-only sleep-interrupted backoff stays active"
    );
    assert!(!eval.backoff_exhausted_until_next_slot);
}

#[test]
fn issue_804_backup_backoff_not_exhausted_when_due_slot_is_none() {
    let now = zdt_at(2026, 11, 23, 10, 0);
    let backup = anchor_backup_with(Schedule::ManualOnly);
    let rs = BackupRuntimeState {
        backoff_attempt: BACKOFF_ATTEMPT_WAIT_FOR_NEXT_SLOT,
        backoff_until: None,
        last_failure_at: Some(now - time::Duration::minutes(1)),
        ..BackupRuntimeState::default()
    };
    let eval = anchor_backup_at(&backup, &rs, None, now);
    assert_eq!(eval.due_slot, None);
    assert!(!eval.in_backoff);
    assert!(!eval.backoff_exhausted_until_next_slot);
}

#[test]
fn issue_804_maintenance_backoff_inactive_without_due_work() {
    let now = zdt_at(2026, 11, 23, 10, 0);
    let dest = anchor_destination(MaintenanceSchedule::default());
    let state = DestinationMaintenanceState {
        baseline_at: Some(now),
        maintenance_backoff_attempt: 1,
        maintenance_backoff_until: Some(now + time::Duration::minutes(5)),
        last_maintenance_failure_at: Some(now - time::Duration::minutes(1)),
        ..DestinationMaintenanceState::default()
    };
    let need = anchor_maintenance_at(&dest, &state, now);
    assert!(!need.prune_due && !need.check_due);
    assert!(!need.in_backoff);
}
