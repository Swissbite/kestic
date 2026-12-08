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
