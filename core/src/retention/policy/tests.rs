// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

fn period(period: RetentionPeriod, within: Option<&str>, oldest: bool) -> ForgetReason {
    ForgetReason::Period {
        period,
        within: within.map(str::to_string),
        oldest,
    }
}

/// AC-M2-06-2: the reasons restic 0.18.0, 0.19.1 and 0.20.0 give for a kept snapshot
/// (checked against temp repositories with every `--keep-*` rule) are read as such.
#[test]
fn ac_m2_06_2_forget_reasons_of_restic_are_read() {
    assert_eq!(
        ForgetReason::parse("last snapshot"),
        Some(ForgetReason::Last)
    );
    assert_eq!(
        ForgetReason::parse("within 3d"),
        Some(ForgetReason::Within("3d".to_string()))
    );
    assert_eq!(
        ForgetReason::parse("hourly snapshot"),
        Some(period(RetentionPeriod::Hourly, None, false))
    );
    assert_eq!(
        ForgetReason::parse("daily snapshot"),
        Some(period(RetentionPeriod::Daily, None, false))
    );
    assert_eq!(
        ForgetReason::parse("weekly snapshot"),
        Some(period(RetentionPeriod::Weekly, None, false))
    );
    assert_eq!(
        ForgetReason::parse("monthly snapshot"),
        Some(period(RetentionPeriod::Monthly, None, false))
    );
    assert_eq!(
        ForgetReason::parse("yearly snapshot"),
        Some(period(RetentionPeriod::Yearly, None, false))
    );
    assert_eq!(
        ForgetReason::parse("oldest yearly snapshot"),
        Some(period(RetentionPeriod::Yearly, None, true))
    );
    assert_eq!(
        ForgetReason::parse("daily within 30d"),
        Some(period(RetentionPeriod::Daily, Some("30d"), false))
    );
    assert_eq!(
        ForgetReason::parse("oldest yearly within 2y5m"),
        Some(period(RetentionPeriod::Yearly, Some("2y5m"), true))
    );
}

/// AC-M2-06-2: a reason Kestic does not know is not guessed.
#[test]
fn ac_m2_06_2_unknown_forget_reasons_are_not_read() {
    assert_eq!(ForgetReason::parse("has tags"), None);
    assert_eq!(ForgetReason::parse("daily"), None);
    assert_eq!(ForgetReason::parse("daily within"), None);
    assert_eq!(ForgetReason::parse("daily within 30x"), None);
    assert_eq!(ForgetReason::parse("within soon"), None);
    assert_eq!(ForgetReason::parse("oldest last snapshot"), None);
}

/// Issue #384 (M6-S64): hourly retention rules (`keep_hourly > 0`, `Unlimited`, or
/// `keep_within_hourly`) paired with a less-than-hourly schedule trigger the condition;
/// `EveryNHours(1)` and policies without hourly rules do not.
#[test]
fn m6_s64_hourly_rule_meets_slower_schedule_condition() {
    use crate::schedule::form::ScheduleDraft;
    use crate::schedule::{Schedule, TimeOfDay, Weekday};
    use jiff::civil::date;

    let mut with_count = RetentionPolicy::empty();
    with_count.keep_hourly = Some(KeepCount::Count(6));
    let mut with_unlimited = RetentionPolicy::empty();
    with_unlimited.keep_hourly = Some(KeepCount::Unlimited);
    let mut with_within = RetentionPolicy::empty();
    with_within.keep_within_hourly = Some(ResticDuration::parse("48h").unwrap());
    let mut with_zero = RetentionPolicy::empty();
    with_zero.keep_hourly = Some(KeepCount::Count(0));
    let standard = RetentionPolicy::standard();

    // (a) RetentionPolicy::has_hourly_rule()
    assert!(with_count.has_hourly_rule(), "(a) keep_hourly > 0");
    assert!(
        with_unlimited.has_hourly_rule(),
        "(a) keep_hourly unlimited"
    );
    assert!(with_within.has_hourly_rule(), "(a) keep_within_hourly");
    assert!(!with_zero.has_hourly_rule(), "(a) keep_hourly == 0 is off");
    assert!(
        !standard.has_hourly_rule(),
        "(a) standard has no hourly rule"
    );

    // (b) Schedule::is_less_than_hourly() & ScheduleDraft::is_less_than_hourly()
    let hourly = Schedule::EveryNHours { interval_hours: 1 };
    let every_2h = Schedule::EveryNHours { interval_hours: 2 };
    let daily = Schedule::Daily {
        time: TimeOfDay::NOON,
    };
    let weekdays = Schedule::SpecificWeekdays {
        weekdays: vec![Weekday::Monday, Weekday::Thursday],
        time: TimeOfDay::NOON,
    };
    let weekly = Schedule::Weekly {
        weekday: Weekday::Sunday,
        time: TimeOfDay::NOON,
    };
    let every_3d = Schedule::EveryNDays {
        interval_days: 3,
        start_date: date(2026, 12, 1),
        time: TimeOfDay::NOON,
    };
    let manual = Schedule::ManualOnly;

    assert!(
        !hourly.is_less_than_hourly(),
        "(b) EveryNHours(1) is hourly"
    );
    assert!(
        every_2h.is_less_than_hourly(),
        "(b) EveryNHours(>1) is slower"
    );
    assert!(daily.is_less_than_hourly(), "(b) Daily is slower");
    assert!(
        weekdays.is_less_than_hourly(),
        "(b) SpecificWeekdays is slower"
    );
    assert!(weekly.is_less_than_hourly(), "(b) Weekly is slower");
    assert!(every_3d.is_less_than_hourly(), "(b) EveryNDays is slower");
    assert!(manual.is_less_than_hourly(), "(b) ManualOnly is slower");

    assert!(
        !ScheduleDraft::EveryNHours { interval_hours: 0 }.is_less_than_hourly(),
        "(b) EveryNHours(0) draft is invalid, not slower"
    );
    assert!(
        !ScheduleDraft::EveryNHours { interval_hours: 1 }.is_less_than_hourly(),
        "(b) EveryNHours(1) draft is hourly"
    );
    assert!(
        ScheduleDraft::EveryNHours { interval_hours: 2 }.is_less_than_hourly(),
        "(b) EveryNHours(2) draft is slower"
    );
    assert!(
        ScheduleDraft::Daily {
            hour: 12,
            minute: 0
        }
        .is_less_than_hourly(),
        "(b) Daily draft is slower"
    );
    assert!(
        ScheduleDraft::SpecificWeekdays {
            weekdays: vec![Weekday::Monday],
            hour: 12,
            minute: 0,
        }
        .is_less_than_hourly(),
        "(b) SpecificWeekdays draft is slower"
    );
    assert!(
        ScheduleDraft::Weekly {
            weekday: Weekday::Sunday,
            hour: 12,
            minute: 0,
        }
        .is_less_than_hourly(),
        "(b) Weekly draft is slower"
    );
    assert!(
        ScheduleDraft::EveryNDays {
            interval_days: 3,
            start_date: "2026-12-01".to_string(),
            hour: 12,
            minute: 0,
        }
        .is_less_than_hourly(),
        "(b) EveryNDays draft is slower"
    );

    // (c) Combined condition
    assert!(!hourly_rule_meets_slower_schedule(&with_count, &hourly));
    assert!(hourly_rule_meets_slower_schedule(&with_count, &every_2h));
    assert!(hourly_rule_meets_slower_schedule(&with_count, &daily));
    assert!(hourly_rule_meets_slower_schedule(&with_within, &manual));
    assert!(!hourly_rule_meets_slower_schedule(&standard, &daily));
    assert!(!hourly_rule_meets_slower_schedule_draft(
        &with_count,
        &ScheduleDraft::EveryNHours { interval_hours: 1 }
    ));
    assert!(hourly_rule_meets_slower_schedule_draft(
        &with_count,
        &ScheduleDraft::ManualOnly
    ));
}

/// AC-M6-45-2 (b): `core` computes the reach of each preset from its rules.
#[test]
fn ac_m6_45_2_b_reach_of_the_presets_follows_from_the_rules() {
    assert_eq!(
        RetentionPolicy::standard().reach(),
        Some(RetentionReach::Days(360)),
        "(b) standard: 12 monthly"
    );
    assert_eq!(
        RetentionPolicy::economical().reach(),
        Some(RetentionReach::Days(28)),
        "(b) economical: 4 weekly"
    );
    assert_eq!(
        RetentionPolicy::long().reach(),
        Some(RetentionReach::Unlimited),
        "(b) long: all yearly"
    );
}

/// AC-M6-45-2 (b): custom rules, by count and by period, reach as far as the oldest span.
#[test]
fn ac_m6_45_2_b_reach_of_custom_rules() {
    let mut policy = RetentionPolicy::empty();
    policy.keep_last = Some(KeepCount::Count(3));
    assert_eq!(policy.reach(), None, "(b) «last 3» has no time span");
    policy.keep_hourly = Some(KeepCount::Count(48));
    assert_eq!(
        policy.reach(),
        Some(RetentionReach::Days(2)),
        "(b) 48 hourly"
    );
    policy.keep_within = Some(ResticDuration::parse("1y6m").expect("1y6m"));
    assert_eq!(
        policy.reach(),
        Some(RetentionReach::Days(545)),
        "(b) all within 1y6m"
    );
    policy.keep_yearly = Some(KeepCount::Count(3));
    assert_eq!(
        policy.reach(),
        Some(RetentionReach::Days(1095)),
        "(b) 3 yearly"
    );
}

/// AC-M6-45-2 (b): a period-specific span counts as its own length, in whole days.
#[test]
fn ac_m6_45_2_b_reach_of_period_specific_spans() {
    let mut policy = RetentionPolicy::empty();
    policy.keep_within_weekly = Some(ResticDuration::parse("2m").expect("2m"));
    assert_eq!(
        policy.reach(),
        Some(RetentionReach::Days(60)),
        "(b) weekly within 2m"
    );
    policy.keep_within_hourly = Some(ResticDuration::parse("36h").expect("36h"));
    assert_eq!(
        policy.reach(),
        Some(RetentionReach::Days(60)),
        "(b) the oldest span wins"
    );
}
