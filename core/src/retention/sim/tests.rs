// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::retention::{ForgetReason, KeepCount, RetentionPeriod, RetentionPolicy};
use jiff::tz::TimeZone;

fn zurich(year: i16, month: i8, day: i8, hour: i8) -> ZonedDateTime {
    jiff::civil::date(year, month, day)
        .at(hour, 0, 0, 0)
        .to_zoned_datetime(TimeZone::get("Europe/Zurich").expect("Europe/Zurich"))
        .expect("valid local time")
}

fn period(period: RetentionPeriod, oldest: bool) -> ForgetReason {
    ForgetReason::Period {
        period,
        within: None,
        oldest,
    }
}

/// The dates (`YYYY-MM-DD`) of the snapshots whose reasons contain `reason`, newest first.
fn dates_with(snaps: &[SimulatedSnapshot], reason: &ForgetReason) -> Vec<String> {
    snaps
        .iter()
        .filter(|s| s.reasons.contains(reason))
        .map(|s| s.time.date().to_string())
        .collect()
}

/// AC-M6-29-1 (a): core plays the standard rules (7 daily, 4 weekly, 12 monthly) on one backup
/// a day over two years, without a repository, and says for every snapshot whether it stays
/// and which rules keep it. Sunday 2026-11-29: the daily rule keeps the last 7 days, the weekly
/// one the newest of 4 ISO weeks, the monthly one the newest of 12 months; 21 stay.
#[test]
fn ac_m6_29_1_example_keeps_by_rule() {
    let now = zurich(2026, 11, 29, 12);
    let snaps = apply_policy(&daily_backups(&now, 730), &RetentionPolicy::standard());

    assert_eq!(snaps.len(), 730, "(a) one snapshot per day over two years");
    assert_eq!(
        snaps[0].reasons,
        vec![
            period(RetentionPeriod::Daily, false),
            period(RetentionPeriod::Weekly, false),
            period(RetentionPeriod::Monthly, false),
        ],
        "(a) the newest snapshot counts for every rule"
    );
    assert_eq!(
        dates_with(&snaps, &period(RetentionPeriod::Daily, false)),
        [
            "2026-11-29",
            "2026-11-28",
            "2026-11-27",
            "2026-11-26",
            "2026-11-25",
            "2026-11-24",
            "2026-11-23"
        ],
        "(a) the daily rule keeps the newest snapshot of 7 days"
    );
    assert_eq!(
        dates_with(&snaps, &period(RetentionPeriod::Weekly, false)),
        ["2026-11-29", "2026-11-22", "2026-11-15", "2026-11-08"],
        "(a) the weekly rule keeps the newest snapshot of 4 ISO weeks"
    );
    assert_eq!(
        dates_with(&snaps, &period(RetentionPeriod::Monthly, false)),
        [
            "2026-11-29",
            "2026-10-31",
            "2026-09-30",
            "2026-08-31",
            "2026-07-31",
            "2026-06-30",
            "2026-05-31",
            "2026-04-30",
            "2026-03-31",
            "2026-02-28",
            "2026-01-31",
            "2025-12-31"
        ],
        "(a) the monthly rule keeps the newest snapshot of 12 months"
    );
    assert_eq!(
        snaps.iter().filter(|s| s.keep).count(),
        21,
        "(a) 21 snapshots stay"
    );
    assert!(
        snaps.iter().all(|s| s.keep == !s.reasons.is_empty()),
        "(a) a snapshot stays exactly when a rule keeps it"
    );
}

/// AC-M6-29-1 (a): a rule by period counts calendar days back from the newest snapshot, with
/// a strict cutoff: «daily within 7d» keeps the snapshots of the last 7 days, not the one exactly
/// 7 days before the newest.
#[test]
fn ac_m6_29_1_period_rules_cut_strictly() {
    let now = zurich(2026, 11, 29, 12);
    let policy = RetentionPolicy {
        keep_within_daily: Some(ResticDuration::parse("7d").expect("7d")),
        ..RetentionPolicy::empty()
    };
    let snaps = apply_policy(&daily_backups(&now, 30), &policy);
    let kept: Vec<String> = snaps
        .iter()
        .filter(|s| s.keep)
        .map(|s| s.time.date().to_string())
        .collect();
    assert_eq!(kept.len(), 7, "(a) 7 days, the cutoff day itself not");
    assert_eq!(kept.last().map(String::as_str), Some("2026-11-23"));
    assert_eq!(
        snaps[0].reasons,
        vec![ForgetReason::Period {
            period: RetentionPeriod::Daily,
            within: Some("7d".to_string()),
            oldest: false,
        }],
        "(a) restic's reason «daily within 7d»"
    );
}

/// AC-M6-29-1 (a): months are subtracted like restic (Go's `AddDate`): one month before
/// 31 March is «31 February», which rolls over to 3 March.
#[test]
fn ac_m6_29_1_period_months_roll_over_like_restic() {
    let latest = zurich(2026, 3, 31, 12);
    let cutoff = ResticDuration::parse("1m")
        .expect("1m")
        .before(&latest)
        .expect("cutoff");
    assert_eq!(cutoff.date().to_string(), "2026-03-03");
    assert_eq!(cutoff.hour(), 12, "the local time of day stays");
    let hours = ResticDuration::parse("48h").expect("48h");
    assert_eq!(
        hours.before(&latest).expect("cutoff").date().to_string(),
        "2026-03-29"
    );
    assert_eq!(
        ResticDuration::parse("1y6m").ok().map(|d| d.to_string()),
        Some("1y6m".to_string())
    );
    assert!(ResticDuration::parse("30x").is_err());
}

/// AC-M6-29-1 (a): a rule by count with counts left also keeps the oldest snapshot, as restic
/// does («oldest yearly snapshot»), and «unlimited» keeps one per bucket over all snapshots.
#[test]
fn ac_m6_29_1_oldest_and_unlimited_like_restic() {
    let now = zurich(2026, 11, 29, 12);
    let policy = RetentionPolicy {
        keep_yearly: Some(KeepCount::Count(5)),
        keep_monthly: Some(KeepCount::Unlimited),
        ..RetentionPolicy::empty()
    };
    let snaps = apply_policy(&daily_backups(&now, 730), &policy);
    assert_eq!(
        dates_with(&snaps, &period(RetentionPeriod::Yearly, false)),
        ["2026-11-29", "2025-12-31", "2024-12-31"],
        "(a) one per year"
    );
    let oldest = snaps.last().expect("oldest");
    assert_eq!(oldest.time.date().to_string(), "2024-11-30");
    assert_eq!(
        oldest.reasons,
        vec![
            period(RetentionPeriod::Monthly, false),
            period(RetentionPeriod::Yearly, true)
        ],
        "(a) the oldest snapshot: a new month, and the oldest one of a year already kept"
    );
    assert_eq!(
        dates_with(&snaps, &period(RetentionPeriod::Monthly, false)).len(),
        25,
        "(a) unlimited: the newest of every month"
    );
}

/// AC-M6-29-1 (a): the rules of a policy, from the finest to the coarsest, and the rule each
/// reason of restic names.
#[test]
fn ac_m6_29_1_rules_of_policy_and_reasons() {
    let policy = RetentionPolicy {
        keep_within_weekly: Some(ResticDuration::parse("6m").expect("6m")),
        keep_last: Some(KeepCount::Count(3)),
        ..RetentionPolicy::standard()
    };
    assert_eq!(
        RetentionRule::active(&policy),
        vec![
            RetentionRule::KeepLast,
            RetentionRule::KeepDaily,
            RetentionRule::KeepWeekly,
            RetentionRule::KeepWithinWeekly,
            RetentionRule::KeepMonthly,
        ]
    );
    let reason = ForgetReason::parse("oldest yearly snapshot").expect("reason");
    assert_eq!(RetentionRule::of_reason(&reason), RetentionRule::KeepYearly);
    let reason = ForgetReason::parse("daily within 30d").expect("reason");
    assert_eq!(
        RetentionRule::of_reason(&reason),
        RetentionRule::KeepWithinDaily
    );
    assert_eq!(
        ForgetReason::parse("oldest yearly snapshot").map(|r| r.to_string()),
        Some("oldest yearly snapshot".to_string())
    );
    assert_eq!(
        ForgetReason::parse("weekly within 6m").map(|r| r.to_string()),
        Some("weekly within 6m".to_string())
    );
}

/// AC-M6-29-1 (a): like restic, a rule by period also keeps the oldest snapshot when it lies
/// inside the period and shares its bucket with a newer one («oldest yearly within 1y»).
#[test]
fn ac_m6_29_1_period_rules_keep_the_oldest_like_restic() {
    let times = [
        zurich(2026, 11, 25, 12),
        zurich(2026, 11, 24, 12),
        zurich(2026, 11, 20, 12),
        zurich(2026, 11, 10, 12),
    ];
    let policy = RetentionPolicy {
        keep_within_yearly: Some(ResticDuration::parse("1y").expect("1y")),
        ..RetentionPolicy::empty()
    };
    let snaps = apply_policy(&times, &policy);
    let kept: Vec<String> = snaps
        .iter()
        .filter(|s| s.keep)
        .map(|s| s.time.date().to_string())
        .collect();
    assert_eq!(
        kept,
        ["2026-11-25", "2026-11-10"],
        "(a) newest and oldest stay"
    );
    assert_eq!(
        snaps[3].reasons,
        vec![ForgetReason::Period {
            period: RetentionPeriod::Yearly,
            within: Some("1y".to_string()),
            oldest: true,
        }],
        "(a) restic's reason «oldest yearly within 1y»"
    );
}

/// AC-M6-29-1 (a): a cutoff on a local time that occurs twice (the end of summer time) is the
/// later of the two moments, as restic computes it; a cutoff restic cannot reach keeps every
/// snapshot instead of failing.
#[test]
fn ac_m6_29_1_cutoff_in_the_repeated_hour_and_out_of_range() {
    let latest = jiff::civil::date(2026, 11, 25)
        .at(2, 30, 0, 0)
        .to_zoned_datetime(TimeZone::get("Europe/Zurich").expect("Europe/Zurich"))
        .expect("valid local time");
    let cutoff = ResticDuration::parse("1m")
        .expect("1m")
        .before(&latest)
        .expect("cutoff");
    assert_eq!(
        cutoff.timestamp().to_string(),
        "2026-10-25T01:30:00Z",
        "(a) 02:30 local in the repeated hour is the later moment (CET)"
    );
    let huge = ResticDuration::parse("9223372036854775807y").expect("parses like restic");
    assert_eq!(huge.before(&latest), None, "an unreachable cutoff");
    let policy = RetentionPolicy {
        keep_within: Some(huge),
        ..RetentionPolicy::empty()
    };
    let snaps = apply_policy(&daily_backups(&latest, 10), &policy);
    assert!(snaps.iter().all(|s| s.keep), "every snapshot is within it");
}

/// AC-M6-29-6 (a), (b): `schedule_backups` generates snapshots according to the configured
/// `Schedule` over 2 years, and `EveryNHours` every 2 hours with `keep_within_hourly: 24h` keeps
/// 12 hourly snapshots under the strict `>` cutoff.
#[test]
fn ac_m6_29_6_schedule_backups_hourly_and_coarser() {
    use crate::schedule::types::{TimeOfDay, Weekday};
    let now = zurich(2026, 11, 29, 12);

    // (a) Every 2 hours over 2 years: 12 hourly snapshots kept within 24h (0h, -2h, ..., -22h).
    let hourly_2h = schedule_backups(&now, 2, &Schedule::EveryNHours { interval_hours: 2 });
    assert_eq!(hourly_2h.len(), 730 * 12, "(a) every 2h over 2 years");
    let policy = RetentionPolicy {
        keep_within_hourly: Some(ResticDuration::parse("24h").expect("24h")),
        ..RetentionPolicy::empty()
    };
    let kept: Vec<_> = apply_policy(&hourly_2h, &policy)
        .into_iter()
        .filter(|s| s.keep)
        .collect();
    assert_eq!(kept.len(), 12, "(a) 12 hourly snapshots kept within 24h");

    // (a) Every 1 hour over 2 years: 17520 slots.
    let hourly_1h = schedule_backups(&now, 2, &Schedule::EveryNHours { interval_hours: 1 });
    assert_eq!(hourly_1h.len(), 730 * 24, "(a) every 1h over 2 years");

    // (b) Daily and ManualOnly fall back to 1 backup per day.
    assert_eq!(
        schedule_backups(&now, 2, &Schedule::ManualOnly).len(),
        730,
        "(b) ManualOnly falls back to daily"
    );
    assert_eq!(
        schedule_backups(
            &now,
            2,
            &Schedule::Daily {
                time: TimeOfDay::NOON
            }
        )
        .len(),
        730,
        "(b) Daily generates 1 backup per day"
    );

    // (b) Weekly: 1 backup per week over 2 years.
    let weekly = schedule_backups(
        &now,
        2,
        &Schedule::Weekly {
            weekday: Weekday::Sunday,
            time: TimeOfDay::NOON,
        },
    );
    assert_eq!(weekly.len(), 105, "(b) Weekly generates 1 backup per week");

    // (b) EveryNDays: 1 backup every 3 days over 2 years.
    let every_3d = schedule_backups(
        &now,
        2,
        &Schedule::EveryNDays {
            interval_days: 3,
            start_date: jiff::civil::date(2026, 1, 1),
            time: TimeOfDay::NOON,
        },
    );
    assert_eq!(
        every_3d.len(),
        244,
        "(b) EveryNDays(3) generates 244 backups"
    );

    // (b) SpecificWeekdays: configured weekdays, empty -> daily, 7 -> daily.
    let two_days = schedule_backups(
        &now,
        2,
        &Schedule::SpecificWeekdays {
            weekdays: vec![Weekday::Monday, Weekday::Thursday],
            time: TimeOfDay::NOON,
        },
    );
    assert!(
        (208..=210).contains(&two_days.len()),
        "(b) 2 weekdays/week over 2 years: {}",
        two_days.len()
    );
    assert_eq!(
        schedule_backups(
            &now,
            2,
            &Schedule::SpecificWeekdays {
                weekdays: Vec::new(),
                time: TimeOfDay::NOON,
            }
        )
        .len(),
        730,
        "(b) empty SpecificWeekdays falls back to daily"
    );
    assert_eq!(
        schedule_backups(
            &now,
            2,
            &Schedule::SpecificWeekdays {
                weekdays: vec![
                    Weekday::Monday,
                    Weekday::Tuesday,
                    Weekday::Wednesday,
                    Weekday::Thursday,
                    Weekday::Friday,
                    Weekday::Saturday,
                    Weekday::Sunday,
                ],
                time: TimeOfDay::NOON,
            }
        )
        .len(),
        730,
        "(b) 7 weekdays treated as daily"
    );
}
