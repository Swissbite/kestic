// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Plays a retention policy on a list of snapshot times the way `restic forget` does, without a
//! repository: which snapshots stay and why.

use crate::retention::{ForgetReason, KeepCount, ResticDuration, RetentionPeriod, RetentionPolicy};
use crate::schedule::types::Schedule;
use jiff::civil::Date;
use jiff::{Span, ZonedDateTime};
use serde::Serialize;

/// One rule of a retention policy (`--keep-daily`, `--keep-within-daily`, …), ordered from the
/// finest to the coarsest; at the same period the rule by count comes first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RetentionRule {
    KeepLast,
    KeepWithin,
    KeepHourly,
    KeepWithinHourly,
    KeepDaily,
    KeepWithinDaily,
    KeepWeekly,
    KeepWithinWeekly,
    KeepMonthly,
    KeepWithinMonthly,
    KeepYearly,
    KeepWithinYearly,
}

impl RetentionRule {
    /// Every rule by unit from the finest to the coarsest, within a unit the rule by count before
    /// the rule by period.
    pub const ALL: [Self; 12] = [
        Self::KeepLast,
        Self::KeepWithin,
        Self::KeepHourly,
        Self::KeepWithinHourly,
        Self::KeepDaily,
        Self::KeepWithinDaily,
        Self::KeepWeekly,
        Self::KeepWithinWeekly,
        Self::KeepMonthly,
        Self::KeepWithinMonthly,
        Self::KeepYearly,
        Self::KeepWithinYearly,
    ];

    /// The span of time one snapshot of the rule stands for; `None` for «last» and «all within».
    pub fn period(self) -> Option<RetentionPeriod> {
        match self {
            Self::KeepLast | Self::KeepWithin => None,
            Self::KeepHourly | Self::KeepWithinHourly => Some(RetentionPeriod::Hourly),
            Self::KeepDaily | Self::KeepWithinDaily => Some(RetentionPeriod::Daily),
            Self::KeepWeekly | Self::KeepWithinWeekly => Some(RetentionPeriod::Weekly),
            Self::KeepMonthly | Self::KeepWithinMonthly => Some(RetentionPeriod::Monthly),
            Self::KeepYearly | Self::KeepWithinYearly => Some(RetentionPeriod::Yearly),
        }
    }

    /// Whether the rule keeps by time period (`--keep-within*`) rather than by count.
    pub fn by_period(self) -> bool {
        matches!(
            self,
            Self::KeepWithin
                | Self::KeepWithinHourly
                | Self::KeepWithinDaily
                | Self::KeepWithinWeekly
                | Self::KeepWithinMonthly
                | Self::KeepWithinYearly
        )
    }

    /// The rule a reason of `restic forget` names.
    pub(super) fn of_reason(reason: &ForgetReason) -> Self {
        match reason {
            ForgetReason::Last => Self::KeepLast,
            ForgetReason::Within(_) => Self::KeepWithin,
            ForgetReason::Period { period, within, .. } => {
                let by_period = within.is_some();
                match (period, by_period) {
                    (RetentionPeriod::Hourly, false) => Self::KeepHourly,
                    (RetentionPeriod::Hourly, true) => Self::KeepWithinHourly,
                    (RetentionPeriod::Daily, false) => Self::KeepDaily,
                    (RetentionPeriod::Daily, true) => Self::KeepWithinDaily,
                    (RetentionPeriod::Weekly, false) => Self::KeepWeekly,
                    (RetentionPeriod::Weekly, true) => Self::KeepWithinWeekly,
                    (RetentionPeriod::Monthly, false) => Self::KeepMonthly,
                    (RetentionPeriod::Monthly, true) => Self::KeepWithinMonthly,
                    (RetentionPeriod::Yearly, false) => Self::KeepYearly,
                    (RetentionPeriod::Yearly, true) => Self::KeepWithinYearly,
                }
            }
        }
    }

    /// The count of a rule by count in `policy`; `None` when it is off or keeps by period.
    pub fn count_in(self, policy: &RetentionPolicy) -> Option<KeepCount> {
        match self {
            Self::KeepLast => policy.keep_last,
            Self::KeepHourly => policy.keep_hourly,
            Self::KeepDaily => policy.keep_daily,
            Self::KeepWeekly => policy.keep_weekly,
            Self::KeepMonthly => policy.keep_monthly,
            Self::KeepYearly => policy.keep_yearly,
            _ => None,
        }
        .filter(|count| *count != KeepCount::Count(0))
    }

    /// The duration of a rule by period in `policy`; `None` when it is off or keeps by count.
    pub fn duration_in(self, policy: &RetentionPolicy) -> Option<ResticDuration> {
        match self {
            Self::KeepWithin => policy.keep_within,
            Self::KeepWithinHourly => policy.keep_within_hourly,
            Self::KeepWithinDaily => policy.keep_within_daily,
            Self::KeepWithinWeekly => policy.keep_within_weekly,
            Self::KeepWithinMonthly => policy.keep_within_monthly,
            Self::KeepWithinYearly => policy.keep_within_yearly,
            _ => None,
        }
    }

    /// The rules that are on in `policy`, from the finest to the coarsest.
    pub(super) fn active(policy: &RetentionPolicy) -> Vec<Self> {
        Self::ALL
            .into_iter()
            .filter(|rule| rule.count_in(policy).is_some() || rule.duration_in(policy).is_some())
            .collect()
    }
}

impl ResticDuration {
    /// The moment this duration before `latest`, computed like restic: the calendar parts as
    /// Go's `AddDate` (an overflowing day rolls into the next month), then the hours.
    pub(super) fn before(&self, latest: &ZonedDateTime) -> Option<ZonedDateTime> {
        let dt = latest.datetime();
        let months = (i64::from(dt.year()) * 12 + i64::from(dt.month()) - 1)
            .checked_sub(self.years().checked_mul(12)?)?
            .checked_sub(self.months())?;
        let year = i16::try_from(months.div_euclid(12)).ok()?;
        let month = i8::try_from(months.rem_euclid(12) + 1).ok()?;
        let first = Date::new(year, month, 1).ok()?;
        let days = (i64::from(dt.day()) - 1).checked_sub(self.days())?;
        let date = first.checked_add(Span::new().try_days(days).ok()?).ok()?;
        let calendar = go_local_time(date.to_datetime(dt.time()), latest.time_zone())?;
        calendar
            .checked_sub(Span::new().try_hours(self.hours()).ok()?)
            .ok()
    }
}

/// The moment of the local time `dt` in `tz` as Go's `time.Date` picks it: in a gap the offset
/// before the gap, in a fold (the repeated hour) the later moment.
fn go_local_time(dt: jiff::civil::DateTime, tz: &jiff::tz::TimeZone) -> Option<ZonedDateTime> {
    let ambiguous = tz.to_ambiguous_zoned_datetime(dt);
    match ambiguous.offset() {
        jiff::tz::AmbiguousOffset::Fold { .. } => ambiguous.later().ok(),
        _ => ambiguous.compatible().ok(),
    }
}

/// One snapshot after the policy was played: kept or not, and the reasons restic would give.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimulatedSnapshot {
    pub time: ZonedDateTime,
    pub keep: bool,
    pub reasons: Vec<ForgetReason>,
}

/// Plays `policy` on snapshots taken at `times` like `restic forget` on one group: newest
/// first, a bucket per hour, day, ISO week, month and year in the snapshot's own local time,
/// periods counted back from the newest snapshot with a strict cutoff. Returns the snapshots
/// newest first; an empty policy keeps every snapshot without a reason.
pub fn apply_policy(times: &[ZonedDateTime], policy: &RetentionPolicy) -> Vec<SimulatedSnapshot> {
    let mut sorted: Vec<ZonedDateTime> = times.to_vec();
    sorted.sort_by_key(|t| std::cmp::Reverse(t.timestamp()));
    let rules = RetentionRule::active(policy);
    let Some(latest) = sorted.first().cloned() else {
        return Vec::new();
    };
    if rules.is_empty() {
        return sorted
            .into_iter()
            .map(|time| SimulatedSnapshot {
                time,
                keep: true,
                reasons: Vec::new(),
            })
            .collect();
    }

    let mut counts: Vec<CountBucket> = rules
        .iter()
        .filter_map(|rule| {
            rule.count_in(policy).map(|count| CountBucket {
                rule: *rule,
                left: match count {
                    KeepCount::Count(n) => Some(n),
                    KeepCount::Unlimited => None,
                },
                last: None,
            })
        })
        .collect();
    let within_all = RetentionRule::KeepWithin
        .duration_in(policy)
        .map(|d| (d, d.before(&latest)));
    let mut withins: Vec<WithinBucket> = rules
        .iter()
        .filter(|rule| rule.by_period() && **rule != RetentionRule::KeepWithin)
        .filter_map(|rule| {
            rule.duration_in(policy).map(|duration| WithinBucket {
                rule: *rule,
                cutoff: duration.before(&latest),
                duration,
                last: None,
            })
        })
        .collect();

    let total = sorted.len();
    sorted
        .into_iter()
        .enumerate()
        .map(|(nr, time)| {
            let mut reasons = Vec::new();
            if let Some((duration, cutoff)) = &within_all
                && after(&time, cutoff.as_ref())
            {
                reasons.push(ForgetReason::Within(duration.to_string()));
            }
            for bucket in &mut counts {
                if bucket.left == Some(0) {
                    continue;
                }
                let value = bucket_value(bucket.rule, &time, nr);
                let is_oldest = nr == total - 1;
                if Some(value) != bucket.last || is_oldest {
                    let same = Some(value) == bucket.last;
                    bucket.last = Some(value);
                    if let Some(left) = bucket.left.as_mut() {
                        *left -= 1;
                    }
                    reasons.push(count_reason(bucket.rule, same));
                }
            }
            for bucket in &mut withins {
                if !after(&time, bucket.cutoff.as_ref()) {
                    continue;
                }
                let value = bucket_value(bucket.rule, &time, nr);
                // Like the rules by count, the oldest snapshot inside the period stays as well.
                if Some(value) != bucket.last || nr == total - 1 {
                    let same = Some(value) == bucket.last;
                    bucket.last = Some(value);
                    reasons.push(ForgetReason::Period {
                        period: bucket.rule.period().unwrap_or(RetentionPeriod::Daily),
                        within: Some(bucket.duration.to_string()),
                        oldest: same,
                    });
                }
            }
            SimulatedSnapshot {
                keep: !reasons.is_empty(),
                time,
                reasons,
            }
        })
        .collect()
}

struct CountBucket {
    rule: RetentionRule,
    /// `None`: unlimited.
    left: Option<u32>,
    last: Option<i64>,
}

struct WithinBucket {
    rule: RetentionRule,
    duration: ResticDuration,
    /// `None` when the cutoff is out of range: every snapshot is after it.
    cutoff: Option<ZonedDateTime>,
    last: Option<i64>,
}

/// Whether `time` is strictly after `cutoff` (`None`: before every time).
fn after(time: &ZonedDateTime, cutoff: Option<&ZonedDateTime>) -> bool {
    cutoff.is_none_or(|c| time.timestamp() > c.timestamp())
}

fn count_reason(rule: RetentionRule, oldest: bool) -> ForgetReason {
    match rule.period() {
        None => ForgetReason::Last,
        Some(period) => ForgetReason::Period {
            period,
            within: None,
            oldest,
        },
    }
}

/// The bucket of `time` for `rule` as restic numbers them; «last» counts each snapshot on its
/// own (its position `nr`).
fn bucket_value(rule: RetentionRule, time: &ZonedDateTime, nr: usize) -> i64 {
    let dt = time.datetime();
    let (y, m, d, h) = (
        i64::from(dt.year()),
        i64::from(dt.month()),
        i64::from(dt.day()),
        i64::from(dt.hour()),
    );
    match rule.period() {
        None => i64::try_from(nr).unwrap_or(i64::MAX),
        Some(RetentionPeriod::Hourly) => y * 1_000_000 + m * 10_000 + d * 100 + h,
        Some(RetentionPeriod::Daily) => y * 10_000 + m * 100 + d,
        Some(RetentionPeriod::Weekly) => {
            let week = dt.date().iso_week_date();
            i64::from(week.year()) * 100 + i64::from(week.week())
        }
        Some(RetentionPeriod::Monthly) => y * 100 + m,
        Some(RetentionPeriod::Yearly) => y,
    }
}

/// One backup a day at the time of day of `now`, the newest at `now`, going back `days` days
/// in the time zone of `now`.
pub(super) fn daily_backups(now: &ZonedDateTime, days: u32) -> Vec<ZonedDateTime> {
    (0..days)
        .filter_map(|k| now.checked_sub(Span::new().days(i64::from(k))).ok())
        .collect()
}

/// Simulated backups over `years` years back from `now` according to `schedule`.
pub(super) fn schedule_backups(
    now: &ZonedDateTime,
    years: i64,
    schedule: &Schedule,
) -> Vec<ZonedDateTime> {
    let days = now
        .checked_sub(Span::new().years(years))
        .ok()
        .and_then(|start| (now.date() - start.date()).get_days().try_into().ok())
        .unwrap_or(730);
    match schedule {
        Schedule::ManualOnly | Schedule::Daily { .. } => daily_backups(now, days),
        Schedule::OnConnect { min_interval_hours } => {
            let step_days = ((*min_interval_hours).div_ceil(24)).max(1);
            (0..)
                .map(|k| k * step_days)
                .take_while(|&d| d < days)
                .filter_map(|d| now.checked_sub(Span::new().days(i64::from(d))).ok())
                .collect()
        }
        Schedule::EveryNHours { interval_hours } => {
            let step = i64::from((*interval_hours).max(1));
            let total_hours = i64::from(days) * 24;
            (0..)
                .map(|k| k * step)
                .take_while(|&h| h < total_hours)
                .filter_map(|h| now.checked_sub(Span::new().hours(h)).ok())
                .collect()
        }
        Schedule::Weekly { .. } => (0..)
            .map(|k| k * 7)
            .take_while(|&d| d < days)
            .filter_map(|d| now.checked_sub(Span::new().days(i64::from(d))).ok())
            .collect(),
        Schedule::EveryNDays { interval_days, .. } => {
            let step = (*interval_days).max(1);
            (0..)
                .map(|k| k * step)
                .take_while(|&d| d < days)
                .filter_map(|d| now.checked_sub(Span::new().days(i64::from(d))).ok())
                .collect()
        }
        Schedule::SpecificWeekdays { weekdays, .. } => {
            let mut active = [false; 7];
            for w in weekdays {
                active[(*w as usize) - 1] = true;
            }
            let count = active.iter().filter(|&&on| on).count();
            if count == 0 || count == 7 {
                return daily_backups(now, days);
            }
            (0..days)
                .filter_map(|k| now.checked_sub(Span::new().days(i64::from(k))).ok())
                .filter(|dt| {
                    usize::try_from(dt.weekday().to_monday_one_offset() - 1)
                        .is_ok_and(|idx| active[idx])
                })
                .collect()
        }
    }
}

#[cfg(test)]
mod tests;
