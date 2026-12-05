// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::clock::FakeClock;
use time::macros::datetime;

const NOW: OffsetDateTime = datetime!(2026-12-01 09:00:00 UTC);

fn clock() -> FakeClock {
    FakeClock::new(NOW)
}

/// AC-M6-05-3: the latest snapshot of `b1` is 3 days old and from host `alt`, this computer is
/// `neu`: taking it over warns that the other computer should stop running it. A snapshot a
/// minute short of 7 days, one ahead of the clock and one without a host warn too.
#[test]
fn ac_m6_05_3_recent_snapshot_of_another_host_warns() {
    let clock = clock();
    assert!(
        adoption_warning(Some(NOW - Duration::days(3)), Some("alt"), "neu", &clock),
        "(b) 3 days, host alt on host neu"
    );
    assert!(
        adoption_warning(
            Some(NOW - Duration::days(7) + Duration::minutes(1)),
            Some("alt"),
            "neu",
            &clock
        ),
        "younger than 7 days"
    );
    assert!(
        adoption_warning(Some(NOW + Duration::hours(2)), Some("alt"), "neu", &clock),
        "a time ahead of the clock counts as young"
    );
    assert!(
        adoption_warning(Some(NOW - Duration::days(3)), None, "neu", &clock),
        "an unknown host counts as another one"
    );
    assert!(
        adoption_warning(Some(NOW - Duration::days(3)), Some(""), "neu", &clock),
        "an empty host counts as another one"
    );
}

/// AC-M6-05-4: no warning when (a) the latest snapshot is 8 days old, or from the same host;
/// exactly 7 days and no time at all do not warn either.
#[test]
fn ac_m6_05_4_old_or_own_snapshot_does_not_warn() {
    let clock = clock();
    assert!(
        !adoption_warning(Some(NOW - Duration::days(8)), Some("alt"), "neu", &clock),
        "(a) 8 days old"
    );
    assert!(
        !adoption_warning(Some(NOW - Duration::days(3)), Some("neu"), "neu", &clock),
        "(a) from the same host"
    );
    assert!(
        !adoption_warning(Some(NOW - Duration::days(7)), Some("alt"), "neu", &clock),
        "7 days is not younger than 7 days"
    );
    assert!(
        !adoption_warning(None, Some("alt"), "neu", &clock),
        "no time, nothing to judge"
    );
}
