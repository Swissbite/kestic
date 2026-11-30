// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S42: the shared texts of the last successful backup and of the relative time, which the
//! overdue card and the overdue notification both show.

use kestic_i18n::messages::{last_success_message, relative_time_message};

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;

/// AC-M6-42-2 (a): a success 3 days ago reads «Last successful: 3 days ago».
#[test]
fn ac_m6_42_2_a_last_success_three_days_ago() {
    let ago = relative_time_message(3 * DAY).english();
    assert_eq!(ago, "3 days ago");
    assert_eq!(
        last_success_message(Some(&ago)).english(),
        "Last successful: 3 days ago"
    );
}

/// AC-M6-42-2 (b): without a successful run the text says so.
#[test]
fn ac_m6_42_2_b_never_successful() {
    assert_eq!(
        last_success_message(None).english(),
        "Never backed up successfully"
    );
}

/// AC-M6-42-2: the relative time picks the unit and the singular or plural form by the count.
#[test]
fn ac_m6_42_2_relative_time_units_and_plural_forms() {
    assert_eq!(relative_time_message(0).english(), "just now");
    assert_eq!(relative_time_message(59).english(), "just now");
    assert_eq!(relative_time_message(MINUTE).english(), "1 minute ago");
    assert_eq!(relative_time_message(5 * MINUTE).english(), "5 minutes ago");
    assert_eq!(relative_time_message(HOUR).english(), "1 hour ago");
    assert_eq!(relative_time_message(23 * HOUR).english(), "23 hours ago");
    assert_eq!(relative_time_message(DAY).english(), "1 day ago");
    assert_eq!(
        relative_time_message(3 * DAY + HOUR).english(),
        "3 days ago"
    );
}

/// AC-M6-42-2: a time in the future (clock moved backwards) reads «just now», not a negative
/// count.
#[test]
fn ac_m6_42_2_relative_time_in_the_future_is_just_now() {
    assert_eq!(relative_time_message(-3 * DAY).english(), "just now");
}
