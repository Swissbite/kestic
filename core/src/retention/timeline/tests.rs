// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::backup::{ForgetPreviewResult, ForgetPreviewSnapshot};
use crate::retention::sim::RetentionRule;
use crate::retention::{KeepCount, ResticDuration, RetentionPolicy};
use time::macros::datetime;

const DAY: f64 = 86_400.0;

fn dur(raw: &str) -> ResticDuration {
    ResticDuration::parse(raw).expect("duration")
}

fn zurich() -> TimezoneSpec {
    TimezoneSpec::Named("Europe/Zurich".to_string())
}

/// Sunday 2026-11-29 12:00 in Zurich.
fn now() -> OffsetDateTime {
    datetime!(2026-11-29 11:00:00 UTC)
}

/// AC-M6-29-4 (a): the axis is compressed: «now» at the right edge, the last week takes about a
/// third of the width, the year before the last one about a tenth; the marks run from «now»
/// back to «2 years ago» at the left edge.
#[test]
fn ac_m6_29_4_axis_is_compressed_with_now_right() {
    let span = 730.0 * DAY;
    assert!(
        (axis_position(0.0, span) - 1.0).abs() < 1e-9,
        "(a) now at x = 1"
    );
    assert!(
        axis_position(span, span).abs() < 1e-9,
        "the span starts at x = 0"
    );
    let week = 1.0 - axis_position(7.0 * DAY, span);
    assert!(week > 0.3, "(a) the last week is wide: {week}");
    let year_before = axis_position(365.0 * DAY, span) - axis_position(730.0 * DAY, span);
    assert!(
        year_before < 0.12,
        "(a) the year before is narrow: {year_before}"
    );
    assert!(
        axis_position(-DAY, span) <= 1.0,
        "a snapshot from the future stays at «now»"
    );

    let timeline = example_timeline(&RetentionPolicy::standard(), now(), &zurich());
    let marks: Vec<(MarkUnit, u32)> = timeline.marks.iter().map(|m| (m.unit, m.amount)).collect();
    assert_eq!(
        marks,
        vec![
            (MarkUnit::Now, 0),
            (MarkUnit::Week, 1),
            (MarkUnit::Month, 1),
            (MarkUnit::Month, 3),
            (MarkUnit::Year, 1),
            (MarkUnit::Year, 2),
        ],
        "(a) the marks of the axis"
    );
    assert!(
        timeline.marks.windows(2).all(|w| w[0].x > w[1].x),
        "(a) the marks run from right to left"
    );
    assert!(
        (timeline.marks[0].x - 1.0).abs() < 1e-9,
        "(a) «now» at the right edge"
    );
    assert!(
        timeline.marks[5].x.abs() < 1e-6,
        "two years ago at the left edge"
    );
}

/// AC-M6-29-4 (b)–(e): one lane per rule with the colour and tick height of its unit, a band per lane
/// from the newest snapshot back as far as the rule reaches (open when it reaches further), a
/// top lane with every snapshot, and the newest snapshot in every lane.
#[test]
fn ac_m6_29_4_lanes_bands_and_ticks() {
    let policy = RetentionPolicy {
        keep_yearly: Some(KeepCount::Unlimited),
        keep_within_daily: Some(dur("14d")),
        ..RetentionPolicy::standard()
    };
    let timeline = example_timeline(&policy, now(), &zurich());
    let rules: Vec<RetentionRule> = timeline.lanes.iter().map(|l| l.rule).collect();
    assert_eq!(
        rules,
        vec![
            RetentionRule::KeepDaily,
            RetentionRule::KeepWithinDaily,
            RetentionRule::KeepWeekly,
            RetentionRule::KeepMonthly,
            RetentionRule::KeepYearly,
        ],
        "(b) one lane per active rule"
    );
    let colors: Vec<usize> = timeline.lanes.iter().map(|l| l.color).collect();
    assert_eq!(
        colors,
        vec![2, 2, 3, 4, 5],
        "(b) a colour per unit: «7 daily» and «daily within 14d» share it"
    );
    let heights: Vec<f64> = timeline.lanes.iter().map(|l| l.tick_height).collect();
    assert!(
        (heights[0] - heights[1]).abs() < 1e-9,
        "(b) one tick height per unit: {heights:?}"
    );
    assert!(
        heights[1..].windows(2).all(|w| w[1] > w[0] + 0.05),
        "(b) a tick height per unit: {heights:?}"
    );
    assert!(heights.iter().all(|h| *h > 0.0 && *h <= 1.0));

    let daily = &timeline.lanes[0];
    assert_eq!(daily.snapshots.len(), 7);
    assert!(
        (daily.band.to_x - 1.0).abs() < 1e-9,
        "(c) the band starts at the newest"
    );
    let seventh = &timeline.snapshots[*daily.snapshots.last().expect("ticks")];
    assert!(
        (daily.band.from_x - seventh.x).abs() < 1e-9,
        "(c) a rule by count reaches back to its oldest snapshot"
    );
    assert!(!daily.band.by_period);
    assert!(!daily.band.open_left, "(c) 7 daily: all counts used");
    let within = &timeline.lanes[1];
    let span = axis_position(14.0 * DAY, 730.0 * DAY);
    assert!(within.band.by_period, "(c) a rule by period");
    assert!(
        (within.band.from_x - span).abs() < 0.01,
        "(c) «daily within 14d» reaches back 14 days: {} vs {span}",
        within.band.from_x
    );
    assert!(
        timeline.lanes[4].band.open_left,
        "(c) «all yearly» reaches further back than the axis"
    );

    assert_eq!(
        timeline.snapshots.len(),
        timeline.kept,
        "(d) the top lane has every snapshot that stays"
    );
    assert!(timeline.snapshots.iter().all(|s| s.keep));
    for lane in &timeline.lanes {
        assert_eq!(
            lane.snapshots.first(),
            Some(&0),
            "(e) the newest snapshot counts for {:?}",
            lane.rule
        );
    }
    let primary: usize = timeline.lanes.iter().map(|l| l.primary).sum();
    assert_eq!(primary, timeline.kept, "every snapshot has one finest rule");
    assert_eq!(
        timeline.snapshots[0].lane,
        Some(0),
        "the newest is a daily one first"
    );
    assert!(
        timeline
            .snapshots
            .windows(2)
            .all(|w| w[0].x > w[1].x && w[0].time > w[1].time),
        "the snapshots newest first, from right to left"
    );
}

/// Every rule of restic on: count and period of every unit.
fn all_rules() -> RetentionPolicy {
    RetentionPolicy {
        keep_last: Some(KeepCount::Count(3)),
        keep_hourly: Some(KeepCount::Count(24)),
        keep_daily: Some(KeepCount::Count(7)),
        keep_weekly: Some(KeepCount::Count(4)),
        keep_monthly: Some(KeepCount::Count(12)),
        keep_yearly: Some(KeepCount::Unlimited),
        keep_within: Some(dur("2d")),
        keep_within_hourly: Some(dur("3d")),
        keep_within_daily: Some(dur("14d")),
        keep_within_weekly: Some(dur("2m")),
        keep_within_monthly: Some(dur("1y")),
        keep_within_yearly: Some(dur("5y")),
    }
}

/// AC-M6-29-4 (b): the colour and the tick height of a lane come from the unit of its rule
/// (snapshots, hour, day, week, month, year), the kind of rule only from its band: rules by
/// count and by period of the same unit share colour and tick height; the six units have six
/// colours and six tick heights, finer units shorter.
#[test]
fn ac_m6_29_4_b_colour_and_tick_height_by_unit() {
    let timeline = example_timeline(&all_rules(), now(), &zurich());
    assert_eq!(timeline.lanes.len(), 12, "a lane per rule");
    let colors: Vec<usize> = timeline.lanes.iter().map(|l| l.color).collect();
    assert_eq!(
        colors,
        vec![0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5],
        "(b) the colour of the unit"
    );
    assert!(
        colors.iter().all(|c| *c < LANE_COLORS),
        "(b) one of the theme colours"
    );
    for pair in timeline.lanes.chunks(2) {
        assert!(
            (pair[0].tick_height - pair[1].tick_height).abs() < 1e-9,
            "(b) {:?} and {:?} share the tick height of their unit",
            pair[0].rule,
            pair[1].rule
        );
        assert!(
            !pair[0].band.by_period,
            "(b) {:?}: a band by count",
            pair[0].rule
        );
        assert!(
            pair[1].band.by_period,
            "(b) {:?}: a band by period",
            pair[1].rule
        );
    }
    let heights: Vec<f64> = timeline
        .lanes
        .iter()
        .step_by(2)
        .map(|l| l.tick_height)
        .collect();
    assert!(
        heights.windows(2).all(|w| w[1] > w[0] + 0.05),
        "(b) a tick height per unit, finer units shorter: {heights:?}"
    );
    assert!(
        heights.iter().all(|h| *h > 0.0 && *h <= 1.0),
        "(b) tick heights are shares of the lane: {heights:?}"
    );
    for rule in RetentionRule::ALL {
        let lane = timeline
            .lanes
            .iter()
            .find(|l| l.rule == rule)
            .expect("a lane per rule");
        assert_eq!(
            lane.color,
            unit_index(rule),
            "(b) the colour of {rule:?} is the index of its unit"
        );
    }

    let one_rule = RetentionPolicy {
        keep_weekly: Some(KeepCount::Count(4)),
        ..RetentionPolicy::empty()
    };
    let alone = example_timeline(&one_rule, now(), &zurich());
    let weekly = timeline
        .lanes
        .iter()
        .find(|l| l.rule == RetentionRule::KeepWeekly)
        .expect("weekly lane");
    assert_eq!(
        alone.lanes[0].color, weekly.color,
        "(b) the colour does not depend on the other rules"
    );
    assert!(
        (alone.lanes[0].tick_height - weekly.tick_height).abs() < 1e-9,
        "(b) the tick height does not depend on the other rules"
    );

    let newest = &timeline.snapshots[0];
    assert_eq!(
        newest.lane,
        Some(0),
        "(b) a snapshot kept by every rule takes the top lane in the colour of its finest rule"
    );
}

/// AC-M6-29-4 (b): the lanes stand in a fixed order, by unit from fine to coarse and within a
/// unit the rule by count before the rule by period, so lanes of the same colour sit next to
/// each other.
#[test]
fn ac_m6_29_4_b_lane_order_by_unit_count_first() {
    let timeline = example_timeline(&all_rules(), now(), &zurich());
    let rules: Vec<RetentionRule> = timeline.lanes.iter().map(|l| l.rule).collect();
    assert_eq!(
        rules,
        vec![
            RetentionRule::KeepLast,
            RetentionRule::KeepWithin,
            RetentionRule::KeepHourly,
            RetentionRule::KeepWithinHourly,
            RetentionRule::KeepDaily,
            RetentionRule::KeepWithinDaily,
            RetentionRule::KeepWeekly,
            RetentionRule::KeepWithinWeekly,
            RetentionRule::KeepMonthly,
            RetentionRule::KeepWithinMonthly,
            RetentionRule::KeepYearly,
            RetentionRule::KeepWithinYearly,
        ],
        "(b) fine to coarse, count before period"
    );
    let units: Vec<usize> = timeline.lanes.iter().map(|l| l.color).collect();
    assert!(
        units.windows(2).all(|w| w[0] <= w[1]),
        "(b) lanes of the same colour sit next to each other: {units:?}"
    );

    let some_rules = RetentionPolicy {
        keep_within_monthly: Some(dur("1y")),
        keep_daily: Some(KeepCount::Count(7)),
        keep_within: Some(dur("2d")),
        keep_monthly: Some(KeepCount::Count(12)),
        ..RetentionPolicy::empty()
    };
    let rules: Vec<RetentionRule> = example_timeline(&some_rules, now(), &zurich())
        .lanes
        .iter()
        .map(|l| l.rule)
        .collect();
    assert_eq!(
        rules,
        vec![
            RetentionRule::KeepWithin,
            RetentionRule::KeepDaily,
            RetentionRule::KeepMonthly,
            RetentionRule::KeepWithinMonthly,
        ],
        "(b) the same order for a part of the rules"
    );
}

/// AC-M6-29-1 (a): the example plays the rules of the form on one backup a day over two years;
/// the reasons are restic's.
#[test]
fn ac_m6_29_1_example_timeline_of_the_rules() {
    let timeline = example_timeline(&RetentionPolicy::standard(), now(), &zurich());
    assert_eq!(timeline.kept, 21, "(a) 21 snapshots stay");
    assert_eq!(timeline.removed, 0, "the example shows only what stays");
    let primaries: Vec<usize> = timeline.lanes.iter().map(|l| l.primary).collect();
    assert_eq!(
        primaries,
        vec![7, 3, 11],
        "(a) 7 daily, 3 weekly, 11 monthly"
    );
    assert_eq!(
        timeline.snapshots[0].reasons,
        vec!["daily snapshot", "weekly snapshot", "monthly snapshot"],
        "(a) reasons as restic writes them"
    );
    let smaller = RetentionPolicy {
        keep_monthly: Some(KeepCount::Count(6)),
        ..RetentionPolicy::standard()
    };
    assert_eq!(
        example_timeline(&smaller, now(), &zurich()).kept,
        15,
        "(a) a changed rule changes the result"
    );
}

fn preview_snapshot(time: &str, action: &str, reasons: &[&str]) -> ForgetPreviewSnapshot {
    ForgetPreviewSnapshot {
        snapshot_id: format!("{time}-{action}"),
        short_id: "abcd1234".to_string(),
        time: time.to_string(),
        hostname: "host".to_string(),
        paths: vec!["/src".to_string()],
        action: action.to_string(),
        reasons: reasons.iter().map(|r| (*r).to_string()).collect(),
    }
}

/// AC-M6-29-3 (a): the preview of a destination becomes the same timeline: kept snapshots with
/// restic's reasons in the lanes of their rules, removed ones in the top lane only.
#[test]
fn ac_m6_29_3_preview_timeline_from_forget_result() {
    let result = ForgetPreviewResult {
        backup_id: "b1".to_string(),
        snapshots: vec![
            preview_snapshot(
                "2026-11-28T12:00:00.5+01:00",
                "keep",
                &["daily snapshot", "weekly snapshot"],
            ),
            preview_snapshot("2026-11-20T12:00:00+01:00", "keep", &["weekly snapshot"]),
            preview_snapshot("2026-11-19T12:00:00+01:00", "remove", &[]),
            preview_snapshot("2026-11-18T12:00:00+01:00", "keep", &["has tags"]),
            preview_snapshot("not a time", "remove", &[]),
        ],
        keep_count: 3,
        remove_count: 2,
    };
    let policy = RetentionPolicy {
        keep_daily: Some(KeepCount::Count(1)),
        keep_weekly: Some(KeepCount::Count(2)),
        ..RetentionPolicy::empty()
    };
    let timeline = preview_timeline(&result, &policy, now(), &zurich());
    assert_eq!(timeline.kept, 3, "(a) kept");
    assert_eq!(
        timeline.removed, 2,
        "(a) removed, also one whose time cannot be read"
    );
    assert_eq!(
        timeline.snapshots.len(),
        4,
        "a time that cannot be read is not drawn"
    );
    assert_eq!(timeline.other, 1, "kept for a reason Kestic does not know");
    let removed = &timeline.snapshots[2];
    assert!(!removed.keep, "(a) the removed snapshot is on the timeline");
    assert_eq!(removed.lane, None, "(a) no rule keeps it");
    assert_eq!(
        timeline.snapshots[0].reasons,
        vec!["daily snapshot", "weekly snapshot"],
        "(a) restic's reasons per snapshot"
    );
    assert_eq!(timeline.lanes[0].snapshots, vec![0]);
    assert_eq!(timeline.lanes[1].snapshots, vec![0, 1]);
    assert!(
        timeline.snapshots[0].x < 1.0,
        "the newest snapshot is a day old: left of «now»"
    );
}

/// AC-M6-29-6 (a), (b): `example_timeline_for_schedule` simulates the backup's configured schedule
/// and keeps 12 hourly snapshots for `EveryNHours(2)` with `keep_within_hourly: 24h`, as well as
/// handling `EveryNHours(1)` with `KeepLast::Unlimited`.
#[test]
fn ac_m6_29_6_example_timeline_for_schedule() {
    use crate::schedule::types::TimeOfDay;

    let hourly_policy = RetentionPolicy {
        keep_within_hourly: Some(dur("24h")),
        ..RetentionPolicy::empty()
    };
    let timeline = example_timeline_for_schedule(
        &hourly_policy,
        &Schedule::EveryNHours { interval_hours: 2 },
        now(),
        &zurich(),
    );
    assert_eq!(timeline.kept, 12, "(a) 12 hourly snapshots kept within 24h");
    assert_eq!(
        timeline.lanes.len(),
        1,
        "(a) one lane for keep_within_hourly"
    );
    assert_eq!(timeline.lanes[0].snapshots.len(), 12);

    // (a) 1h + Unlimited stays snappy and keeps all 17520 snapshots.
    let unlimited_policy = RetentionPolicy {
        keep_last: Some(KeepCount::Unlimited),
        ..RetentionPolicy::empty()
    };
    let unlimited = example_timeline_for_schedule(
        &unlimited_policy,
        &Schedule::EveryNHours { interval_hours: 1 },
        now(),
        &zurich(),
    );
    assert_eq!(
        unlimited.kept,
        730 * 24,
        "(a) all 17520 hourly snapshots kept"
    );

    // (b) Daily matches `example_timeline`.
    let standard = RetentionPolicy::standard();
    assert_eq!(
        example_timeline_for_schedule(
            &standard,
            &Schedule::Daily {
                time: TimeOfDay::NOON
            },
            now(),
            &zurich(),
        )
        .kept,
        example_timeline(&standard, now(), &zurich()).kept,
        "(b) Daily matches example_timeline"
    );
}
