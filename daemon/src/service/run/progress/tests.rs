// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use time::Duration;
use time::macros::datetime;

#[test]
fn ac_m9_155_2_error_publish_pacing() {
    let t0 = datetime!(2026-12-01 10:00:00 UTC);
    // Errors 1..=16 always publish even when the clock has not moved.
    for n in 1..=16 {
        assert!(
            should_publish_error(n, Some(t0), t0),
            "(c) error {n} must publish immediately"
        );
    }
    // Beyond 16, publish without a previous timestamp, skip before 250 ms, allow at 250 ms.
    assert!(
        should_publish_error(17, None, t0),
        "(c) error 17 without previous publish"
    );
    assert!(
        !should_publish_error(17, Some(t0), t0 + Duration::milliseconds(249)),
        "(c) error 17 at 249 ms must be paced"
    );
    assert!(
        should_publish_error(17, Some(t0), t0 + Duration::milliseconds(250)),
        "(c) error 17 at 250 ms must publish"
    );
}
