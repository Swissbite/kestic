// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Texts of retention rules and of the retention preview (`forget --dry-run`).

use crate::i18n::{i18n, i18np};
use crate::qt_bridge::ffi;
use crate::time_texts::format_datetime_display;
use crate::ui_texts::GuiText;
use kestic_core::backup::ForgetPreviewResult;
use kestic_core::model::{ForgetReason, RetentionPeriod};
use kestic_core::retention::RetentionReach;
use serde::Serialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// A rule «keep … within `duration`»: per `period`, or all snapshots without one.
pub(super) fn within_text(period: Option<RetentionPeriod>, duration: &str) -> String {
    let text = match period {
        None => i18n("all within %1"),
        Some(RetentionPeriod::Hourly) => i18n("hourly within %1"),
        Some(RetentionPeriod::Daily) => i18n("daily within %1"),
        Some(RetentionPeriod::Weekly) => i18n("weekly within %1"),
        Some(RetentionPeriod::Monthly) => i18n("monthly within %1"),
        Some(RetentionPeriod::Yearly) => i18n("yearly within %1"),
    };
    text.subs(&[&duration_words(duration)])
}

/// A restic duration (`14d`, `1y6m`, `36h`) in words and in the GUI language, with the plural
/// of each unit («2 years 6 months»), for the phrase «within …» (German takes the dative). Units stand in the order years, months, days, hours;
/// text that is not a restic duration stays as it is.
pub(super) fn duration_words(raw: &str) -> String {
    let Some(amounts) = parse_duration_amounts(raw) else {
        return raw.trim().to_string();
    };
    let [years, months, days, hours] = amounts;
    let parts = [
        (years, i18np("%1 year", "%1 years", years, &[])),
        (months, i18np("%1 month", "%1 months", months, &[])),
        (days, i18np("%1 day", "%1 days", days, &[])),
        (hours, i18np("%1 hour", "%1 hours", hours, &[])),
    ];
    parts
        .into_iter()
        .filter(|(amount, _)| *amount > 0)
        .map(|(_, text)| text)
        .collect::<Vec<_>>()
        .join(" ")
}

/// The years, months, days and hours of a restic duration; `None` unless it is only
/// `<number><y|m|d|h>` chunks, each unit at most once, and not zero altogether.
fn parse_duration_amounts(raw: &str) -> Option<[u64; 4]> {
    let mut amounts = [0u64; 4];
    let mut number: Option<u64> = None;
    for c in raw.trim().chars() {
        if let Some(digit) = c.to_digit(10) {
            let n = number.unwrap_or(0);
            number = Some(n.checked_mul(10)?.checked_add(u64::from(digit))?);
            continue;
        }
        let slot = match c {
            'y' => 0,
            'm' => 1,
            'd' => 2,
            'h' => 3,
            _ => return None,
        };
        if amounts[slot] != 0 {
            return None;
        }
        amounts[slot] = number.take()?;
    }
    if number.is_some() || amounts.iter().all(|a| *a == 0) {
        return None;
    }
    Some(amounts)
}

/// How far back a policy reaches, rounded to the unit a person thinks in («reaches back about
/// 1 year»). A span within 10 % of whole years counts in years, otherwise short spans count in
/// days, weeks or months.
pub(super) fn reach_text(reach: RetentionReach) -> String {
    let RetentionReach::Days(days) = reach else {
        return i18n("reaches back without limit").to_string();
    };
    let n = days.saturating_add(182) / 365;
    let nearest_years_days = n * 365;
    if days >= 330 && days.abs_diff(nearest_years_days) * 10 <= 365 {
        return i18np(
            "reaches back about %1 year",
            "reaches back about %1 years",
            n,
            &[],
        );
    }
    if days < 14 {
        return i18np(
            "reaches back about %1 day",
            "reaches back about %1 days",
            days,
            &[],
        );
    }
    if days < 60 {
        let n = days.div_ceil(7);
        return i18np(
            "reaches back about %1 week",
            "reaches back about %1 weeks",
            n,
            &[],
        );
    }
    let n = days.div_ceil(30);
    i18np(
        "reaches back about %1 month",
        "reaches back about %1 months",
        n,
        &[],
    )
}

fn period_reason_text(period: RetentionPeriod) -> String {
    match period {
        RetentionPeriod::Hourly => i18n("hourly snapshot"),
        RetentionPeriod::Daily => i18n("daily snapshot"),
        RetentionPeriod::Weekly => i18n("weekly snapshot"),
        RetentionPeriod::Monthly => i18n("monthly snapshot"),
        RetentionPeriod::Yearly => i18n("yearly snapshot"),
    }
    .to_string()
}

/// Why the preview keeps a snapshot, in the GUI language; a reason Kestic does not know is
/// shown as restic writes it.
pub(super) fn forget_reason_text(raw: &str) -> String {
    let Some(reason) = ForgetReason::parse(raw) else {
        return raw.trim().to_string();
    };
    match reason {
        ForgetReason::Last => i18n("latest snapshot").to_string(),
        ForgetReason::Within(duration) => within_text(None, &duration),
        ForgetReason::Period {
            period,
            within,
            oldest,
        } => {
            let text = match within {
                Some(duration) => within_text(Some(period), &duration),
                None => period_reason_text(period),
            };
            if oldest {
                i18n("%1 (oldest)").subs(&[&text])
            } else {
                text
            }
        }
    }
}

/// One snapshot of the retention preview as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(super) struct RetentionPreviewRow {
    short_id: String,
    /// `"keep"` or `"remove"`.
    action: String,
    /// Local date and time like everywhere else («2026-11-22 21:13»).
    time_text: String,
    /// The reasons for keeping it, separated by commas; empty for a snapshot to remove.
    reasons_text: String,
    /// The time and the reasons as restic writes them, for the timeline.
    pub(super) time: String,
    reasons: Vec<String>,
}

/// The retention preview as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct RetentionPreviewView {
    keep_count: usize,
    remove_count: usize,
    /// «3 snapshots kept · 2 snapshots would be removed»
    summary: String,
    pub(super) snapshots: Vec<RetentionPreviewRow>,
}

fn summary_text(keep: usize, remove: usize) -> String {
    if remove == 0 {
        let count = ffi::format_count(i64::try_from(keep).unwrap_or(i64::MAX));
        return i18n("No snapshots would be removed (%1 kept).").subs(&[&count]);
    }
    GuiText::TwoParts.with_args(&[
        &i18np("%1 snapshot kept", "%1 snapshots kept", keep, &[]),
        &i18np(
            "%1 snapshot would be removed",
            "%1 snapshots would be removed",
            remove,
            &[],
        ),
    ])
}

pub(crate) fn retention_preview_view(result: &ForgetPreviewResult) -> RetentionPreviewView {
    let snapshots = result
        .snapshots
        .iter()
        .map(|s| RetentionPreviewRow {
            short_id: s.short_id.clone(),
            action: s.action.clone(),
            time_text: OffsetDateTime::parse(&s.time, &Rfc3339)
                .map_or_else(|_| s.time.clone(), format_datetime_display),
            reasons_text: s
                .reasons
                .iter()
                .map(|r| forget_reason_text(r))
                .collect::<Vec<_>>()
                .join(", "),
            time: s.time.clone(),
            reasons: s.reasons.clone(),
        })
        .collect();
    RetentionPreviewView {
        keep_count: result.keep_count,
        remove_count: result.remove_count,
        summary: summary_text(result.keep_count, result.remove_count),
        snapshots,
    }
}

#[cfg(test)]
mod tests;
