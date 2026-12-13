// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests of `retention_timeline_view`: lane names, axis marks and the sentence below the
//! retention timeline.

use super::*;
use kestic_core::model::{KeepCount, ResticDuration, Schedule};
use kestic_core::retention::timeline::{
    Timeline, example_timeline, example_timeline_for_schedule, preview_timeline,
};
use kestic_core::schedule::scheduler::TimezoneSpec;
use kestic_core::schedule::types::{TimeOfDay, Weekday};
use time::macros::datetime;

fn zurich() -> TimezoneSpec {
    TimezoneSpec::Named("Europe/Zurich".to_string())
}

fn timeline_of(policy: &RetentionPolicy) -> Timeline {
    example_timeline(policy, datetime!(2026-11-29 11:00:00 UTC), &zurich())
}

fn example(policy: &RetentionPolicy) -> TimelineView {
    let schedule = Schedule::default_scheduled();
    timeline_view(
        &timeline_of(policy),
        policy,
        TimelineSource::Example(&schedule),
    )
}

/// AC-M6-29-5 (a): below the chart a sentence gives the numbers per rule: the example with one
/// backup a day (every snapshot counted once, for its finest rule), rules by period with their
/// duration.
#[test]
fn ac_m6_29_5_sentence_per_rule() {
    let view = example(&RetentionPolicy::standard());
    assert_eq!(
        view.sentence,
        "With one backup a day, 21 snapshots are kept: 7 daily, 3 weekly, 11 monthly.",
        "(a) the numbers per rule"
    );
    let policy = RetentionPolicy {
        keep_last: Some(KeepCount::Count(2)),
        keep_within_weekly: Some(ResticDuration::parse("2m").expect("duration")),
        ..RetentionPolicy::empty()
    };
    assert_eq!(
        example(&policy).sentence,
        "With one backup a day, 10 snapshots are kept: 2 latest, 8 weekly within 2 months.",
        "(a) rules by count and by period"
    );
}

/// AC-M6-29-5 (a): in the preview the sentence gives the kept snapshots of the destination per
/// rule and how many would be removed.
#[test]
fn ac_m6_29_5_preview_sentence_with_removed() {
    let rows = vec![
        PreviewSnapshotInput {
            time: "2026-11-28T12:00:00+01:00".to_string(),
            action: "keep".to_string(),
            reasons: vec!["daily snapshot".to_string()],
        },
        PreviewSnapshotInput {
            time: "2026-11-27T12:00:00+01:00".to_string(),
            action: "remove".to_string(),
            reasons: Vec::new(),
        },
        PreviewSnapshotInput {
            time: "2026-11-26T12:00:00+01:00".to_string(),
            action: "remove".to_string(),
            reasons: Vec::new(),
        },
    ];
    let policy = RetentionPolicy {
        keep_daily: Some(KeepCount::Count(1)),
        ..RetentionPolicy::empty()
    };
    let timeline = preview_timeline(
        &preview_result_of(&rows),
        &policy,
        datetime!(2026-11-29 11:00:00 UTC),
        &zurich(),
    );
    let view = timeline_view(&timeline, &policy, TimelineSource::Preview);
    assert_eq!(
        view.sentence, "1 snapshot is kept: 1 daily. 2 snapshots would be removed.",
        "(a) kept per rule and removed"
    );
    assert_eq!(view.snapshots[1].detail, "would be removed");
    assert!(!view.snapshots[1].keep, "AC-M6-29-3 (a): drawn as removed");
    assert_eq!(view.snapshots[1].lane, -1);
}

/// AC-M6-29-4 (a), (b), (e): the marks of the axis, the name of each lane and the details of a
/// snapshot (date and every reason) in the GUI language.
#[test]
fn ac_m6_29_4_marks_lanes_and_details() {
    let policy = RetentionPolicy {
        keep_within_daily: Some(ResticDuration::parse("14d").expect("duration")),
        ..RetentionPolicy::standard()
    };
    let view = example(&policy);
    let marks: Vec<&str> = view.marks.iter().map(|m| m.text.as_str()).collect();
    assert_eq!(
        marks,
        [
            "now",
            "1 week ago",
            "1 month ago",
            "3 months ago",
            "1 year ago",
            "2 years ago"
        ],
        "(a) «now» first, at the right edge"
    );
    let labels: Vec<&str> = view.lanes.iter().map(|l| l.label.as_str()).collect();
    assert_eq!(
        labels,
        ["7 daily", "daily within 14 days", "4 weekly", "12 monthly"],
        "(b) one lane per rule"
    );
    assert_eq!(
        view.snapshots[0].time_text,
        crate::time_texts::format_datetime_display(timeline_of(&policy).snapshots[0].time),
        "(e) the date of the newest in the date format of the locale"
    );
    assert_eq!(
        view.snapshots[0].detail,
        "daily snapshot, weekly snapshot, monthly snapshot, daily within 14 days",
        "(e) the newest counts for every rule"
    );
    assert_eq!(
        view.lanes[0].ticks.len(),
        7,
        "(b) the ticks of the daily rule"
    );
}

/// AC-M6-29-4 (d): the top lane draws every snapshot, but snapshots on the same spot of the axis
/// (hourly backups years ago) share one tick, so a long history stays light to draw.
#[test]
fn ac_m6_29_4_top_lane_shares_ticks_on_one_spot() {
    let rows: Vec<PreviewSnapshotInput> = (0..2000)
        .map(|h| PreviewSnapshotInput {
            time: format!("2024-06-{:02}T{:02}:00:00Z", 1 + h / 24 % 28, h % 24),
            action: "remove".to_string(),
            reasons: Vec::new(),
        })
        .collect();
    let policy = RetentionPolicy {
        keep_daily: Some(KeepCount::Count(1)),
        ..RetentionPolicy::empty()
    };
    let timeline = preview_timeline(
        &preview_result_of(&rows),
        &policy,
        datetime!(2026-11-29 11:00:00 UTC),
        &zurich(),
    );
    let view = timeline_view(&timeline, &policy, TimelineSource::Preview);
    assert_eq!(view.snapshots.len(), 2000, "(e) details for every snapshot");
    assert!(
        view.top_ticks.len() < 200,
        "(d) far fewer ticks than snapshots: {}",
        view.top_ticks.len()
    );
    assert!(!view.top_ticks.is_empty(), "(d) the snapshots are drawn");
}

/// AC-M6-29-4 (b): the page gets per lane the colour and tick height of the unit and the kind
/// of its band; «7 daily» and «daily within 14 days» look alike but for the band. A tick of the top
/// lane kept by several rules takes the lane of its finest rule.
#[test]
fn ac_m6_29_4_b_lane_view_unit_and_kind() {
    let policy = RetentionPolicy {
        keep_within_daily: Some(ResticDuration::parse("14d").expect("duration")),
        ..RetentionPolicy::standard()
    };
    let view = example(&policy);
    let colors: Vec<usize> = view.lanes.iter().map(|l| l.color).collect();
    assert_eq!(colors, [2, 2, 3, 4], "(b) the colour of the unit");
    assert!(
        (view.lanes[0].tick_height - view.lanes[1].tick_height).abs() < 1e-9,
        "(b) the tick height of the unit"
    );
    assert!(
        view.lanes[2].tick_height > view.lanes[1].tick_height,
        "(b) weekly ticks are taller than daily ones"
    );
    let kinds: Vec<bool> = view.lanes.iter().map(|l| l.by_period).collect();
    assert_eq!(
        kinds,
        [false, true, false, false],
        "(b) the band tells the kind"
    );
    assert_eq!(
        view.top_ticks[0].lane, 0,
        "(b) the newest, kept by every rule, takes the lane of «7 daily»"
    );
}

/// AC-M6-29-6 (a)–(c): the summary sentence below the chart reflects the backup's configured
/// schedule, and `EveryNHours(1)` with `KeepLast::Unlimited` keeps all 17520 snapshots while
/// bounding the serialized `snapshots` list.
#[test]
fn ac_m6_29_6_schedule_sentences_and_unlimited_cap() {
    let hourly_policy = RetentionPolicy {
        keep_within_hourly: Some(ResticDuration::parse("24h").expect("24h")),
        ..RetentionPolicy::empty()
    };
    let every_2h = Schedule::EveryNHours { interval_hours: 2 };
    let tl_2h = example_timeline_for_schedule(
        &hourly_policy,
        &every_2h,
        datetime!(2026-11-29 11:00:00 UTC),
        &zurich(),
    );
    let view_2h = timeline_view(&tl_2h, &hourly_policy, TimelineSource::Example(&every_2h));
    assert_eq!(
        view_2h.sentence,
        "With a backup every 2 hours, 12 snapshots are kept: 12 hourly within 24 hours.",
        "(c) every 2 hours sentence"
    );

    let every_1h = Schedule::EveryNHours { interval_hours: 1 };
    let tl_1h = example_timeline_for_schedule(
        &hourly_policy,
        &every_1h,
        datetime!(2026-11-29 11:00:00 UTC),
        &zurich(),
    );
    let view_1h = timeline_view(&tl_1h, &hourly_policy, TimelineSource::Example(&every_1h));
    assert_eq!(
        view_1h.sentence,
        "With one backup per hour, 24 snapshots are kept: 24 hourly within 24 hours.",
        "(c) every 1 hour sentence"
    );

    let one_latest = RetentionPolicy {
        keep_last: Some(KeepCount::Count(1)),
        ..RetentionPolicy::empty()
    };
    let weekly = Schedule::Weekly {
        weekday: Weekday::Sunday,
        time: TimeOfDay::NOON,
    };
    let tl_weekly = example_timeline_for_schedule(
        &one_latest,
        &weekly,
        datetime!(2026-11-29 11:00:00 UTC),
        &zurich(),
    );
    assert_eq!(
        timeline_view(&tl_weekly, &one_latest, TimelineSource::Example(&weekly)).sentence,
        "With one backup a week, 1 snapshot is kept: 1 latest.",
        "(c) weekly singular sentence"
    );

    let every_3d: Schedule = serde_json::from_str(
        r#"{"kind":"every_n_days","interval_days":3,"start_date":"2026-01-01","hour":12,"minute":0}"#,
    )
    .expect("every_3d schedule");
    let tl_3d = example_timeline_for_schedule(
        &one_latest,
        &every_3d,
        datetime!(2026-11-29 11:00:00 UTC),
        &zurich(),
    );
    assert_eq!(
        timeline_view(&tl_3d, &one_latest, TimelineSource::Example(&every_3d)).sentence,
        "With a backup every 3 days, 1 snapshot is kept: 1 latest.",
        "(c) every N days sentence"
    );

    let three_per_week = Schedule::SpecificWeekdays {
        weekdays: vec![Weekday::Monday, Weekday::Wednesday, Weekday::Friday],
        time: TimeOfDay::NOON,
    };
    let tl_3w = example_timeline_for_schedule(
        &one_latest,
        &three_per_week,
        datetime!(2026-11-29 11:00:00 UTC),
        &zurich(),
    );
    assert_eq!(
        timeline_view(
            &tl_3w,
            &one_latest,
            TimelineSource::Example(&three_per_week)
        )
        .sentence,
        "With 3 backups a week, 1 snapshot is kept: 1 latest.",
        "(c) specific weekdays sentence"
    );

    // Unlimited on 1h schedule caps serialized snapshots while keeping exact `kept` count.
    let unlimited = RetentionPolicy {
        keep_last: Some(KeepCount::Unlimited),
        ..RetentionPolicy::empty()
    };
    let tl_unlim = example_timeline_for_schedule(
        &unlimited,
        &every_1h,
        datetime!(2026-11-29 11:00:00 UTC),
        &zurich(),
    );
    let view_unlim = timeline_view(&tl_unlim, &unlimited, TimelineSource::Example(&every_1h));
    assert_eq!(view_unlim.kept, 730 * 24, "(a) exact kept count preserved");
    assert!(
        view_unlim.snapshots.len() < 4000,
        "(a) serialized snapshots capped: {}",
        view_unlim.snapshots.len()
    );
}
