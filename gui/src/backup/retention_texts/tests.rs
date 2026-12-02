// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests of `retention_texts`: reasons, times and summary of the retention preview.

use super::*;
use kestic_core::backup::ForgetPreviewSnapshot;
use time::macros::datetime;

fn snapshot(short_id: &str, time: &str, action: &str, reasons: &[&str]) -> ForgetPreviewSnapshot {
    ForgetPreviewSnapshot {
        snapshot_id: format!("{short_id}00000000"),
        short_id: short_id.to_string(),
        time: time.to_string(),
        hostname: "laptop".to_string(),
        paths: vec!["/home/u/docs".to_string()],
        action: action.to_string(),
        reasons: reasons.iter().map(|r| (*r).to_string()).collect(),
    }
}

/// AC-M2-06-2: the reason of a kept snapshot is named in the GUI language, not as restic's
/// English text: (a) `--keep-last`, (b) a period rule, (c) a period rule with a duration,
/// (d) `--keep-within`, (e) the oldest snapshot of a rule; (f) an unknown reason stays as
/// restic writes it.
#[test]
fn ac_m2_06_2_forget_reasons_are_translated() {
    assert_eq!(
        forget_reason_text("last snapshot"),
        "latest snapshot",
        "(a)"
    );
    assert_eq!(
        forget_reason_text("daily snapshot"),
        "daily snapshot",
        "(b)"
    );
    assert_eq!(
        forget_reason_text("monthly within 1y"),
        "monthly within 1 year",
        "(c)"
    );
    assert_eq!(forget_reason_text("within 3d"), "all within 3 days", "(d)");
    assert_eq!(
        forget_reason_text("oldest yearly snapshot"),
        "yearly snapshot (oldest)",
        "(e)"
    );
    assert_eq!(forget_reason_text("has tags"), "has tags", "(f)");
}

/// AC-M2-06-2: the preview page gets (a) a summary of kept and removed snapshots, (b) the time
/// of each snapshot as local date and time instead of restic's timestamp and (c) its reasons
/// joined; (d) without removals the summary says that nothing would be removed.
#[test]
fn ac_m2_06_2_retention_preview_view_has_summary_times_and_reasons() {
    let result = ForgetPreviewResult {
        backup_id: "b1".to_string(),
        snapshots: vec![
            snapshot(
                "983dd427",
                "2026-11-23T05:21:25.940293187Z",
                "keep",
                &["last snapshot", "daily snapshot"],
            ),
            snapshot("f00bdf7c", "2026-11-22T05:21:25.54754729Z", "remove", &[]),
            snapshot("605b3cca", "2026-11-21T05:21:25.186644429Z", "remove", &[]),
        ],
        keep_count: 1,
        remove_count: 2,
    };
    let view = retention_preview_view(&result);
    assert_eq!(
        view.summary, "1 snapshot kept · 2 snapshots would be removed",
        "(a)"
    );
    assert_eq!(
        view.snapshots[0].time_text,
        format_datetime_display(datetime!(2026-11-23 05:21:25.940293187 UTC)),
        "(b)"
    );
    assert_eq!(
        view.snapshots[0].reasons_text, "latest snapshot, daily snapshot",
        "(c)"
    );
    assert_eq!(
        view.snapshots[1].reasons_text, "",
        "(c) nothing for a removal"
    );

    let kept_only = ForgetPreviewResult {
        snapshots: vec![result.snapshots[0].clone()],
        keep_count: 1,
        remove_count: 0,
        ..result
    };
    assert_eq!(
        retention_preview_view(&kept_only).summary,
        "No snapshots would be removed (1 kept).",
        "(d)"
    );
}

/// AC-M2-06-2: the time of a snapshot is shown in local time whatever offset restic writes
/// (`TZ` of the backing-up machine); a time that cannot be read is shown as restic wrote it.
#[test]
fn ac_m2_06_2_retention_preview_times_with_offsets_and_unreadable_times() {
    let result = ForgetPreviewResult {
        backup_id: "b1".to_string(),
        snapshots: vec![
            snapshot(
                "a1b2c3d4",
                "2026-11-23T10:51:25.5+05:45",
                "keep",
                &["last snapshot"],
            ),
            snapshot("e5f6a7b8", "2026-11-23T05:06:25.5Z", "remove", &[]),
            snapshot("c9d0e1f2", "garbage", "remove", &[]),
        ],
        keep_count: 1,
        remove_count: 2,
    };
    let view = retention_preview_view(&result);
    assert_eq!(
        view.snapshots[0].time_text, view.snapshots[1].time_text,
        "same moment, other offset"
    );
    assert_eq!(view.snapshots[2].time_text, "garbage", "unreadable time");
}

/// #322: a restic duration is written in words with the plural of each unit: (a) every unit
/// `y`, `m`, `d`, `h` in the singular and (b) in the plural, (c) combinations in the order
/// years, months, days, hours, (d) the same unit twice is not a restic duration, (e) a rule text and (f) the
/// sentence of a reason use the words; (g) other text stays as it is.
#[test]
fn m6_322_durations_are_written_in_words() {
    assert_eq!(duration_words("1y"), "1 year", "(a) y");
    assert_eq!(duration_words("1m"), "1 month", "(a) m");
    assert_eq!(duration_words("1d"), "1 day", "(a) d");
    assert_eq!(duration_words("1h"), "1 hour", "(a) h");
    assert_eq!(duration_words("2y"), "2 years", "(b) y");
    assert_eq!(duration_words("6m"), "6 months", "(b) m");
    assert_eq!(duration_words("14d"), "14 days", "(b) d");
    assert_eq!(duration_words("48h"), "48 hours", "(b) h");
    assert_eq!(duration_words("2y6m"), "2 years 6 months", "(c) y m");
    assert_eq!(
        duration_words("1y2m3d4h"),
        "1 year 2 months 3 days 4 hours",
        "(c) all"
    );
    assert_eq!(duration_words("1d1y"), "1 year 1 day", "(c) order");
    assert_eq!(
        duration_words("1d2d"),
        "1d2d",
        "(d) a unit twice stays as it is"
    );
    assert_eq!(
        within_text(Some(RetentionPeriod::Daily), "14d"),
        "daily within 14 days",
        "(e)"
    );
    assert_eq!(
        forget_reason_text("within 1y6m"),
        "all within 1 year 6 months",
        "(f)"
    );
    assert_eq!(duration_words("soon"), "soon", "(g) text");
    assert_eq!(duration_words("14"), "14", "(g) no unit");
    assert_eq!(duration_words("0d"), "0d", "(g) zero");
}
