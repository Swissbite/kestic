// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The retention timeline: which snapshots stay, which rule keeps each one and how far back
//! each rule reaches, on a compressed time axis with «now» at the right edge (x = 1).

use crate::backup::ForgetPreviewResult;
use crate::retention::sim::{RetentionRule, apply_policy, schedule_backups};
use crate::retention::{ForgetReason, KeepCount, RetentionPeriod, RetentionPolicy};
use crate::schedule::scheduler::TimezoneSpec;
use crate::schedule::types::Schedule;
use jiff::{Span, Timestamp, ZonedDateTime};
use time::OffsetDateTime;

/// The years of the assumed schedule of the example (one backup a day) and the shortest span
/// of the axis; older snapshots widen it.
const EXAMPLE_YEARS: i64 = 2;

/// The number of lane colours: one per unit (snapshots, hour, day, week, month, year).
const LANE_COLORS: usize = 6;

/// The age (seconds) at which the axis has given half of its compression: one day.
const AXIS_SCALE_SECS: f64 = 86_400.0;

/// The tick height of the finest unit; the coarsest has 1.0.
const LOWEST_TICK: f64 = 0.4;

/// The unit of a mark of the time axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MarkUnit {
    Now,
    Week,
    Month,
    Year,
}

/// A labelled point of the time axis («now», «1 week ago», «3 months ago», …).
#[derive(Debug, Clone, PartialEq)]
pub struct AxisMark {
    pub x: f64,
    pub unit: MarkUnit,
    pub amount: u32,
}

/// One snapshot on the timeline.
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineSnapshot {
    pub x: f64,
    pub time: OffsetDateTime,
    pub keep: bool,
    /// The rules that keep it, from the finest to the coarsest.
    pub(super) rules: Vec<RetentionRule>,
    /// The reasons as restic writes them.
    pub reasons: Vec<String>,
    /// The lane of its finest rule, whose colour and tick height it takes in the top lane;
    /// `None` for a snapshot that goes or one kept for a reason Kestic does not know.
    pub lane: Option<usize>,
}

/// How far back a rule reaches: from `from_x` to the newest snapshot at `to_x`.
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineBand {
    pub from_x: f64,
    pub to_x: f64,
    pub by_period: bool,
    /// The rule reaches further back than the band shows: past the axis, or it has counts left
    /// for older snapshots.
    pub open_left: bool,
}

/// The lane of one active rule.
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineLane {
    pub rule: RetentionRule,
    /// Index into the theme colours of the lanes, below `LANE_COLORS`: the unit of the rule
    /// (`unit_index`), the same for its rule by count and by period.
    pub color: usize,
    /// Height of its ticks as a share of the lane: one per unit, finer units shorter.
    pub tick_height: f64,
    pub band: TimelineBand,
    /// The snapshots (indexes into [`Timeline::snapshots`]) the rule keeps.
    pub snapshots: Vec<usize>,
    /// The number of snapshots whose finest rule this is.
    pub primary: usize,
}

/// The whole timeline, snapshots newest first.
#[derive(Debug, Clone, PartialEq)]
pub struct Timeline {
    pub marks: Vec<AxisMark>,
    pub snapshots: Vec<TimelineSnapshot>,
    pub lanes: Vec<TimelineLane>,
    pub kept: usize,
    pub removed: usize,
    /// Kept snapshots without a rule Kestic knows (e.g. kept by `restic` for their tags).
    pub other: usize,
}

/// The x position (0 to 1, «now» at 1) of a snapshot `age_secs` old on an axis that reaches
/// `span_secs` back: logarithmic, so the last days are wide and the years narrow.
fn axis_position(age_secs: f64, span_secs: f64) -> f64 {
    let age = age_secs.clamp(0.0, span_secs.max(0.0));
    let full = (1.0 + span_secs.max(1.0) / AXIS_SCALE_SECS).ln();
    1.0 - (1.0 + age / AXIS_SCALE_SECS).ln() / full
}

/// The timeline of `policy` on the assumed schedule: one backup a day over two years up to
/// `now`, in the time zone `tz`. Only the snapshots that stay are on it.
pub fn example_timeline(
    policy: &RetentionPolicy,
    now: OffsetDateTime,
    tz: &TimezoneSpec,
) -> Timeline {
    example_timeline_for_schedule(policy, &Schedule::default_scheduled(), now, tz)
}

/// The timeline of `policy` on `schedule` over two years up to `now`, in the time zone `tz`.
/// Only the snapshots that stay are on it.
pub fn example_timeline_for_schedule(
    policy: &RetentionPolicy,
    schedule: &Schedule,
    now: OffsetDateTime,
    tz: &TimezoneSpec,
) -> Timeline {
    let now = to_zoned(now, tz);
    let entries = apply_policy(&schedule_backups(&now, EXAMPLE_YEARS, schedule), policy)
        .into_iter()
        .filter(|s| s.keep)
        .map(|s| Entry {
            rules: rules_of(&s.reasons),
            reasons: s.reasons.iter().map(ToString::to_string).collect(),
            time: s.time,
            keep: true,
        })
        .collect();
    build(entries, policy, &now)
}

/// The timeline of a retention preview (`forget --dry-run --json`) of `policy`: every snapshot
/// of the backup with restic's verdict and reasons, seen from `now` in the time zone `tz`. A
/// snapshot whose time cannot be read is counted but not drawn.
pub fn preview_timeline(
    result: &ForgetPreviewResult,
    policy: &RetentionPolicy,
    now: OffsetDateTime,
    tz: &TimezoneSpec,
) -> Timeline {
    let now = to_zoned(now, tz);
    let zone = now.time_zone().clone();
    let entries = result
        .snapshots
        .iter()
        .filter_map(|s| {
            let time = s
                .time
                .parse::<Timestamp>()
                .ok()?
                .to_zoned_datetime(zone.clone());
            let parsed: Vec<ForgetReason> = s
                .reasons
                .iter()
                .filter_map(|r| ForgetReason::parse(r))
                .collect();
            Some(Entry {
                time,
                keep: s.action == "keep",
                rules: rules_of(&parsed),
                reasons: s.reasons.iter().map(|r| r.trim().to_string()).collect(),
            })
        })
        .collect::<Vec<Entry>>();
    let mut timeline = build(entries, policy, &now);
    // A snapshot whose time cannot be read has no place on the axis; it still counts.
    let unplaced: Vec<&str> = result
        .snapshots
        .iter()
        .filter(|s| s.time.parse::<Timestamp>().is_err())
        .map(|s| s.action.as_str())
        .collect();
    let unplaced_kept = unplaced.iter().filter(|a| **a == "keep").count();
    timeline.kept += unplaced_kept;
    timeline.other += unplaced_kept;
    timeline.removed += unplaced.len() - unplaced_kept;
    timeline
}

struct Entry {
    time: ZonedDateTime,
    keep: bool,
    rules: Vec<RetentionRule>,
    reasons: Vec<String>,
}

fn to_zoned(now: OffsetDateTime, tz: &TimezoneSpec) -> ZonedDateTime {
    Timestamp::from_nanosecond(now.unix_timestamp_nanos())
        .unwrap_or(Timestamp::UNIX_EPOCH)
        .to_zoned_datetime(tz.resolve())
}

fn to_offset_date_time(time: &ZonedDateTime) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp_nanos(time.timestamp().as_nanosecond())
        .unwrap_or(OffsetDateTime::UNIX_EPOCH)
}

fn rules_of(reasons: &[ForgetReason]) -> Vec<RetentionRule> {
    let mut rules: Vec<RetentionRule> = reasons.iter().map(RetentionRule::of_reason).collect();
    rules.sort();
    rules.dedup();
    rules
}

/// Seconds from `then` to `now`.
fn age_secs(now: &ZonedDateTime, then: &ZonedDateTime) -> f64 {
    let nanos = now.timestamp().as_nanosecond() - then.timestamp().as_nanosecond();
    nanos as f64 / 1e9
}

/// What every band of a timeline is measured against.
struct Axis<'a> {
    now: &'a ZonedDateTime,
    span: f64,
    /// The newest snapshot and its position.
    latest: Option<&'a ZonedDateTime>,
    latest_x: f64,
}

fn build(mut entries: Vec<Entry>, policy: &RetentionPolicy, now: &ZonedDateTime) -> Timeline {
    entries.sort_by_key(|e| std::cmp::Reverse(e.time.timestamp()));
    let min_span = now
        .checked_sub(Span::new().years(EXAMPLE_YEARS))
        .map_or(730.0 * 86_400.0, |start| age_secs(now, &start));
    let span = entries
        .last()
        .map_or(min_span, |oldest| age_secs(now, &oldest.time).max(min_span));
    let rules = RetentionRule::active(policy);

    let snapshots: Vec<TimelineSnapshot> = entries
        .iter()
        .map(|e| TimelineSnapshot {
            x: axis_position(age_secs(now, &e.time), span),
            time: to_offset_date_time(&e.time),
            keep: e.keep,
            lane: if e.keep {
                e.rules
                    .iter()
                    .find_map(|r| rules.iter().position(|l| l == r))
            } else {
                None
            },
            rules: e.rules.clone(),
            reasons: e.reasons.clone(),
        })
        .collect();

    let axis = Axis {
        now,
        span,
        latest: entries.first().map(|e| &e.time),
        latest_x: snapshots.first().map_or(1.0, |s| s.x),
    };
    let lanes = rules
        .iter()
        .enumerate()
        .map(|(i, rule)| {
            let kept: Vec<usize> = snapshots
                .iter()
                .enumerate()
                .filter(|(_, s)| s.keep && s.rules.contains(rule))
                .map(|(n, _)| n)
                .collect();
            let primary = snapshots.iter().filter(|s| s.lane == Some(i)).count();
            TimelineLane {
                rule: *rule,
                color: unit_index(*rule),
                tick_height: tick_height(*rule),
                band: band(*rule, policy, &kept, &snapshots, &axis),
                snapshots: kept,
                primary,
            }
        })
        .collect();

    let kept = snapshots.iter().filter(|s| s.keep).count();
    Timeline {
        marks: marks(now, span),
        other: snapshots
            .iter()
            .filter(|s| s.keep && s.lane.is_none())
            .count(),
        removed: snapshots.len() - kept,
        kept,
        snapshots,
        lanes,
    }
}

/// The unit of `rule` from the finest to the coarsest: 0 for snapshots («last», «all within»),
/// then hour, day, week, month and year.
fn unit_index(rule: RetentionRule) -> usize {
    match rule.period() {
        None => 0,
        Some(RetentionPeriod::Hourly) => 1,
        Some(RetentionPeriod::Daily) => 2,
        Some(RetentionPeriod::Weekly) => 3,
        Some(RetentionPeriod::Monthly) => 4,
        Some(RetentionPeriod::Yearly) => 5,
    }
}

/// The tick height of the lanes of `rule`'s unit: from [`LOWEST_TICK`] for snapshots up to 1.0
/// for years, so the height tells the unit apart where the colour does not.
fn tick_height(rule: RetentionRule) -> f64 {
    LOWEST_TICK + (1.0 - LOWEST_TICK) * unit_index(rule) as f64 / (LANE_COLORS - 1) as f64
}

fn band(
    rule: RetentionRule,
    policy: &RetentionPolicy,
    kept: &[usize],
    snapshots: &[TimelineSnapshot],
    axis: &Axis<'_>,
) -> TimelineBand {
    let latest_x = axis.latest_x;
    if let Some(duration) = rule.duration_in(policy) {
        let cutoff = axis.latest.and_then(|l| duration.before(l));
        let age = cutoff
            .as_ref()
            .map_or(f64::INFINITY, |c| age_secs(axis.now, c));
        return TimelineBand {
            from_x: axis_position(age, axis.span),
            to_x: latest_x,
            by_period: true,
            open_left: age > axis.span,
        };
    }
    let oldest_x = kept.last().map_or(latest_x, |&n| snapshots[n].x);
    let open_left = match rule.count_in(policy) {
        Some(KeepCount::Count(n)) => kept.len() < usize::try_from(n).unwrap_or(usize::MAX),
        _ => true,
    };
    TimelineBand {
        from_x: oldest_x,
        to_x: latest_x,
        by_period: false,
        open_left,
    }
}

/// «now», 1 week, 1 month, 3 months and 1 year ago, and the whole years at the left edge when
/// the axis reaches back two years or more.
fn marks(now: &ZonedDateTime, span: f64) -> Vec<AxisMark> {
    let mut out = vec![AxisMark {
        x: 1.0,
        unit: MarkUnit::Now,
        amount: 0,
    }];
    let back = |span_back: Span| now.checked_sub(span_back).ok();
    let mut years = 1;
    let candidates = [
        (MarkUnit::Week, 1, back(Span::new().weeks(1))),
        (MarkUnit::Month, 1, back(Span::new().months(1))),
        (MarkUnit::Month, 3, back(Span::new().months(3))),
        (MarkUnit::Year, 1, back(Span::new().years(1))),
    ];
    for (unit, amount, then) in candidates {
        if let Some(then) = then {
            out.push(AxisMark {
                x: axis_position(age_secs(now, &then), span),
                unit,
                amount,
            });
        }
    }
    while back(Span::new().years(years + 1)).is_some_and(|then| age_secs(now, &then) <= span + 1.0)
    {
        years += 1;
    }
    if years >= 2
        && let Some(then) = back(Span::new().years(years))
    {
        out.push(AxisMark {
            x: axis_position(age_secs(now, &then), span),
            unit: MarkUnit::Year,
            amount: u32::try_from(years).unwrap_or(u32::MAX),
        });
    }
    out
}

#[cfg(test)]
mod tests;
