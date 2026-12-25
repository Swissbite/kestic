// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The retention timeline as the page draws it: positions from `core`, texts in the GUI
//! language (lane names, axis marks, details per snapshot and the sentence below the chart).

use crate::backup::retention_texts::{duration_words, forget_reason_text};
use crate::backup::summary_texts::{retention_rule_duration, retention_rule_text};
use crate::i18n::{i18n, i18np};
use crate::time_texts::format_datetime_display;
use kestic_core::backup::{ForgetPreviewResult, ForgetPreviewSnapshot};
use kestic_core::model::{RetentionPolicy, Schedule};
use kestic_core::retention::sim::RetentionRule;
use kestic_core::retention::timeline::{
    AxisMark, MarkUnit, Timeline, TimelineLane, TimelineSnapshot,
};
use serde::Serialize;

/// Where the timeline comes from: the example on the backup's schedule, or the preview of the
/// destination's snapshots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TimelineSource<'a> {
    Example(&'a Schedule),
    Preview,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct MarkView {
    x: f64,
    pub(super) text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct LaneView {
    /// The rule as the policy names it (`keep_daily`).
    rule: RetentionRule,
    /// «7 daily», «daily within 14 days».
    label: String,
    color: usize,
    tick_height: f64,
    band_from: f64,
    band_to: f64,
    by_period: bool,
    open_left: bool,
    /// The x positions of the snapshots the rule keeps.
    ticks: Vec<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct SnapshotView {
    x: f64,
    keep: bool,
    /// The lane of its finest rule, −1 for none.
    lane: i64,
    time_text: String,
    /// The reasons in the GUI language, or that it would be removed.
    detail: String,
}

/// One tick of the top lane as it is drawn: snapshots that fall on the same spot of the axis
/// share it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(super) struct TickView {
    x: f64,
    keep: bool,
    /// The lane of its finest rule, −1 for none.
    lane: i64,
}

/// The positions the chart tells apart: finer than any window is wide.
const TICK_STEPS: f64 = 4000.0;

/// `x` on the grid of [`TICK_STEPS`], to find ticks on the same spot.
fn tick_step(x: f64) -> f64 {
    (x * TICK_STEPS).round()
}

/// The timeline with every text the page shows.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub(crate) struct TimelineView {
    pub(super) marks: Vec<MarkView>,
    pub(super) lanes: Vec<LaneView>,
    pub(super) snapshots: Vec<SnapshotView>,
    /// The ticks of the top lane; [`Self::snapshots`] holds every snapshot for the details.
    pub(super) top_ticks: Vec<TickView>,
    /// The text equivalent below the chart: the numbers per rule.
    pub(super) sentence: String,
    kept: usize,
    removed: usize,
}

fn mark_text(mark: &AxisMark) -> String {
    match mark.unit {
        MarkUnit::Now => i18n("now").to_string(),
        MarkUnit::Week => i18np("%1 week ago", "%1 weeks ago", mark.amount, &[]),
        MarkUnit::Month => i18np("%1 month ago", "%1 months ago", mark.amount, &[]),
        MarkUnit::Year => i18np("%1 year ago", "%1 years ago", mark.amount, &[]),
    }
}

/// «7 daily», «3 weekly within 6 months»: `n` snapshots whose finest rule is `rule`.
fn rule_count_text(rule: RetentionRule, n: usize, policy: &RetentionPolicy) -> String {
    let duration = retention_rule_duration(rule, policy).unwrap_or_default();
    let words = duration_words(&duration);
    let d = words.as_str();
    match rule {
        RetentionRule::KeepLast => i18np("%1 latest", "%1 latest", n, &[]),
        RetentionRule::KeepWithin => i18np("%1 within %2", "%1 within %2", n, &[d]),
        RetentionRule::KeepHourly => i18np("%1 hourly", "%1 hourly", n, &[]),
        RetentionRule::KeepWithinHourly => {
            i18np("%1 hourly within %2", "%1 hourly within %2", n, &[d])
        }
        RetentionRule::KeepDaily => i18np("%1 daily", "%1 daily", n, &[]),
        RetentionRule::KeepWithinDaily => {
            i18np("%1 daily within %2", "%1 daily within %2", n, &[d])
        }
        RetentionRule::KeepWeekly => i18np("%1 weekly", "%1 weekly", n, &[]),
        RetentionRule::KeepWithinWeekly => {
            i18np("%1 weekly within %2", "%1 weekly within %2", n, &[d])
        }
        RetentionRule::KeepMonthly => i18np("%1 monthly", "%1 monthly", n, &[]),
        RetentionRule::KeepWithinMonthly => {
            i18np("%1 monthly within %2", "%1 monthly within %2", n, &[d])
        }
        RetentionRule::KeepYearly => i18np("%1 yearly", "%1 yearly", n, &[]),
        RetentionRule::KeepWithinYearly => {
            i18np("%1 yearly within %2", "%1 yearly within %2", n, &[d])
        }
    }
}

enum ExampleCadence {
    Daily,
    Hourly,
    EveryNHours(u32),
    Weekly,
    EveryNDays(u32),
    PerWeek(usize),
}

fn example_cadence(schedule: &Schedule) -> ExampleCadence {
    match schedule {
        Schedule::ManualOnly | Schedule::Daily { .. } => ExampleCadence::Daily,
        Schedule::OnConnect { min_interval_hours } => {
            let step_days = ((*min_interval_hours).div_ceil(24)).max(1);
            if step_days == 1 {
                ExampleCadence::Daily
            } else {
                ExampleCadence::EveryNDays(step_days)
            }
        }
        Schedule::EveryNHours { interval_hours } => {
            let n = (*interval_hours).max(1);
            if n == 1 {
                ExampleCadence::Hourly
            } else {
                ExampleCadence::EveryNHours(n)
            }
        }
        Schedule::Weekly { .. } => ExampleCadence::Weekly,
        Schedule::EveryNDays { interval_days, .. } => {
            let n = (*interval_days).max(1);
            if n == 1 {
                ExampleCadence::Daily
            } else {
                ExampleCadence::EveryNDays(n)
            }
        }
        Schedule::SpecificWeekdays { weekdays, .. } => {
            let mut active = [false; 7];
            for w in weekdays {
                active[(*w as usize) - 1] = true;
            }
            match active.iter().filter(|&&on| on).count() {
                0 | 7 => ExampleCadence::Daily,
                1 => ExampleCadence::Weekly,
                n => ExampleCadence::PerWeek(n),
            }
        }
    }
}

/// The sentence below the chart: how many snapshots stay, by their finest rule, and in the
/// preview how many would be removed.
fn timeline_sentence(
    timeline: &Timeline,
    policy: &RetentionPolicy,
    source: TimelineSource<'_>,
) -> String {
    let mut parts: Vec<String> = timeline
        .lanes
        .iter()
        .filter(|lane| lane.primary > 0)
        .map(|lane| rule_count_text(lane.rule, lane.primary, policy))
        .collect();
    if timeline.other > 0 {
        parts.push(i18np(
            "%1 for other reasons",
            "%1 for other reasons",
            timeline.other,
            &[],
        ));
    }
    let parts = parts.join(", ");
    match source {
        TimelineSource::Example(schedule) => match example_cadence(schedule) {
            ExampleCadence::Daily => i18np(
                "With one backup a day, %1 snapshot is kept: %2.",
                "With one backup a day, %1 snapshots are kept: %2.",
                timeline.kept,
                &[&parts],
            ),
            ExampleCadence::Hourly => i18np(
                "With one backup per hour, %1 snapshot is kept: %2.",
                "With one backup per hour, %1 snapshots are kept: %2.",
                timeline.kept,
                &[&parts],
            ),
            ExampleCadence::EveryNHours(n) => {
                let n_str = n.to_string();
                i18np(
                    "With a backup every %2 hours, %1 snapshot is kept: %3.",
                    "With a backup every %2 hours, %1 snapshots are kept: %3.",
                    timeline.kept,
                    &[&n_str, &parts],
                )
            }
            ExampleCadence::Weekly => i18np(
                "With one backup a week, %1 snapshot is kept: %2.",
                "With one backup a week, %1 snapshots are kept: %2.",
                timeline.kept,
                &[&parts],
            ),
            ExampleCadence::EveryNDays(n) => {
                let n_str = n.to_string();
                i18np(
                    "With a backup every %2 days, %1 snapshot is kept: %3.",
                    "With a backup every %2 days, %1 snapshots are kept: %3.",
                    timeline.kept,
                    &[&n_str, &parts],
                )
            }
            ExampleCadence::PerWeek(n) => {
                let n_str = n.to_string();
                i18np(
                    "With %2 backups a week, %1 snapshot is kept: %3.",
                    "With %2 backups a week, %1 snapshots are kept: %3.",
                    timeline.kept,
                    &[&n_str, &parts],
                )
            }
        },
        TimelineSource::Preview => {
            let kept = i18np(
                "%1 snapshot is kept: %2.",
                "%1 snapshots are kept: %2.",
                timeline.kept,
                &[&parts],
            );
            if timeline.removed == 0 {
                kept
            } else {
                let removed = i18np(
                    "%1 snapshot would be removed.",
                    "%1 snapshots would be removed.",
                    timeline.removed,
                    &[],
                );
                format!("{kept} {removed}")
            }
        }
    }
}

fn lane_view(lane: &TimelineLane, timeline: &Timeline, policy: &RetentionPolicy) -> LaneView {
    LaneView {
        rule: lane.rule,
        label: retention_rule_text(lane.rule, policy).unwrap_or_default(),
        color: lane.color,
        tick_height: lane.tick_height,
        band_from: lane.band.from_x,
        band_to: lane.band.to_x,
        by_period: lane.band.by_period,
        open_left: lane.band.open_left,
        ticks: {
            let mut ticks: Vec<f64> = lane
                .snapshots
                .iter()
                .map(|&n| timeline.snapshots[n].x)
                .collect();
            ticks.dedup_by(|b, a| tick_step(*a) == tick_step(*b));
            ticks
        },
    }
}

fn snapshot_view(snapshot: &TimelineSnapshot) -> SnapshotView {
    let detail = if snapshot.keep {
        snapshot
            .reasons
            .iter()
            .map(|r| forget_reason_text(r))
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        i18n("would be removed").to_string()
    };
    SnapshotView {
        x: snapshot.x,
        keep: snapshot.keep,
        lane: snapshot
            .lane
            .and_then(|l| i64::try_from(l).ok())
            .unwrap_or(-1),
        time_text: format_datetime_display(snapshot.time),
        detail,
    }
}

/// The ticks of the top lane, one per spot, lane and verdict; snapshots are newest first, so
/// ticks on the same spot follow each other.
fn top_ticks(timeline: &Timeline) -> Vec<TickView> {
    let mut ticks: Vec<TickView> = timeline
        .snapshots
        .iter()
        .map(|s| TickView {
            x: s.x,
            keep: s.keep,
            lane: s.lane.and_then(|l| i64::try_from(l).ok()).unwrap_or(-1),
        })
        .collect();
    ticks.dedup_by(|b, a| tick_step(a.x) == tick_step(b.x) && a.keep == b.keep && a.lane == b.lane);
    ticks
}

/// The timeline of `policy` as the page draws it.
pub(crate) fn timeline_view(
    timeline: &Timeline,
    policy: &RetentionPolicy,
    source: TimelineSource<'_>,
) -> TimelineView {
    let snapshots =
        if matches!(source, TimelineSource::Example(_)) && timeline.snapshots.len() > 2000 {
            let mut filtered: Vec<&TimelineSnapshot> = timeline.snapshots.iter().collect();
            filtered.dedup_by(|b, a| tick_step(a.x) == tick_step(b.x));
            filtered.into_iter().map(snapshot_view).collect()
        } else {
            timeline.snapshots.iter().map(snapshot_view).collect()
        };
    TimelineView {
        marks: timeline
            .marks
            .iter()
            .map(|m| MarkView {
                x: m.x,
                text: mark_text(m),
            })
            .collect(),
        lanes: timeline
            .lanes
            .iter()
            .map(|lane| lane_view(lane, timeline, policy))
            .collect(),
        snapshots,
        top_ticks: top_ticks(timeline),
        sentence: timeline_sentence(timeline, policy, source),
        kept: timeline.kept,
        removed: timeline.removed,
    }
}

/// The snapshots of a preview row by row as the timeline reads them back from the page.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
pub(crate) struct PreviewSnapshotInput {
    pub(super) time: String,
    action: String,
    #[serde(default)]
    reasons: Vec<String>,
}

/// The preview result the timeline needs from the rows the page holds.
pub(crate) fn preview_result_of(rows: &[PreviewSnapshotInput]) -> ForgetPreviewResult {
    let snapshots: Vec<ForgetPreviewSnapshot> = rows
        .iter()
        .map(|r| ForgetPreviewSnapshot {
            snapshot_id: String::new(),
            short_id: String::new(),
            time: r.time.clone(),
            hostname: String::new(),
            paths: Vec::new(),
            action: r.action.clone(),
            reasons: r.reasons.clone(),
        })
        .collect();
    let keep_count = snapshots.iter().filter(|s| s.action == "keep").count();
    ForgetPreviewResult {
        backup_id: String::new(),
        remove_count: snapshots.len() - keep_count,
        keep_count,
        snapshots,
    }
}

#[cfg(test)]
mod tests;
