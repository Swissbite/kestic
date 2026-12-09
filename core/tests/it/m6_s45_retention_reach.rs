// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S45: how far back a retention policy reaches follows from its rules.

use kestic_core::retention::{KeepCount, ResticDuration, RetentionPolicy, RetentionReach};

/// AC-M6-45-2 (b): `core` computes the reach of each preset from its rules.
#[test]
fn ac_m6_45_2_b_reach_of_the_presets_follows_from_the_rules() {
    assert_eq!(
        RetentionPolicy::standard().reach(),
        Some(RetentionReach::Days(360)),
        "(b) standard: 12 monthly"
    );
    assert_eq!(
        RetentionPolicy::economical().reach(),
        Some(RetentionReach::Days(28)),
        "(b) economical: 4 weekly"
    );
    assert_eq!(
        RetentionPolicy::long().reach(),
        Some(RetentionReach::Unlimited),
        "(b) long: all yearly"
    );
}

/// AC-M6-45-2 (b): custom rules, by count and by period, reach as far as the oldest span.
#[test]
fn ac_m6_45_2_b_reach_of_custom_rules() {
    let mut policy = RetentionPolicy::empty();
    policy.keep_last = Some(KeepCount::Count(3));
    assert_eq!(policy.reach(), None, "(b) «last 3» has no time span");
    policy.keep_hourly = Some(KeepCount::Count(48));
    assert_eq!(
        policy.reach(),
        Some(RetentionReach::Days(2)),
        "(b) 48 hourly"
    );
    policy.keep_within = Some(ResticDuration::parse("1y6m").expect("1y6m"));
    assert_eq!(
        policy.reach(),
        Some(RetentionReach::Days(545)),
        "(b) all within 1y6m"
    );
    policy.keep_yearly = Some(KeepCount::Count(3));
    assert_eq!(
        policy.reach(),
        Some(RetentionReach::Days(1095)),
        "(b) 3 yearly"
    );
}

/// AC-M6-45-2 (b): a period-specific span counts as its own length, in whole days.
#[test]
fn ac_m6_45_2_b_reach_of_period_specific_spans() {
    let mut policy = RetentionPolicy::empty();
    policy.keep_within_weekly = Some(ResticDuration::parse("2m").expect("2m"));
    assert_eq!(
        policy.reach(),
        Some(RetentionReach::Days(60)),
        "(b) weekly within 2m"
    );
    policy.keep_within_hourly = Some(ResticDuration::parse("36h").expect("36h"));
    assert_eq!(
        policy.reach(),
        Some(RetentionReach::Days(60)),
        "(b) the oldest span wins"
    );
}
