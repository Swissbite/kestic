// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use time::macros::datetime;

#[test]
fn fake_clock_advances_and_resets_cleanly() {
    let clock = FakeClock::new(datetime!(2026-12-01 12:00:00 UTC));
    assert_eq!(clock.now_utc(), datetime!(2026-12-01 12:00:00 UTC));

    clock.advance(Duration::from_hours(2));
    assert_eq!(clock.now_utc(), datetime!(2026-12-01 14:00:00 UTC));

    clock.set(datetime!(2026-12-02 09:30:00 UTC));
    assert_eq!(clock.now_utc(), datetime!(2026-12-02 09:30:00 UTC));
}

#[test]
fn elapsed_ms_is_zero_when_the_clock_went_backwards() {
    let start = datetime!(2026-12-01 12:00:00 UTC);
    let end = datetime!(2026-12-01 12:00:01.250 UTC);
    assert_eq!(elapsed_ms(start, end), 1250);
    assert_eq!(elapsed_ms(end, start), 0);
}

#[test]
fn system_clock_returns_plausible_utc_timestamp() {
    let clock = SystemClock;
    assert!(clock.now_utc().year() >= 2026);
}
