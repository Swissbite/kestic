// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S43: the hint on a manual-only backup that has not been backed up for a while
//! (`AC-M6-43-2`) and its threshold in the configuration (`AC-M6-43-5`).

use kestic_core::clock::{Clock, FakeClock};
use kestic_core::config::{AppConfig, load_optional_config, save_config};
use kestic_core::manual_hint::{DEFAULT_MANUAL_ONLY_HINT_DAYS, manual_only_unsaved_days};
use kestic_core::model::{Schedule, TimeOfDay};
use std::fs;
use time::Duration;
use time::macros::datetime;

fn clock() -> FakeClock {
    FakeClock::new(datetime!(2026-12-01 12:00:00 UTC))
}

/// AC-M6-43-2: a manual-only backup whose last success lies at least the threshold back gets
/// the hint with the whole days since; a scheduled one, a recent one and one that never
/// succeeded do not.
#[test]
fn ac_m6_43_2_manual_only_hint_after_threshold() {
    let now = clock().now_utc();
    let ten_days_ago = Some(now - Duration::days(10) - Duration::hours(3));
    assert_eq!(
        manual_only_unsaved_days(&Schedule::ManualOnly, ten_days_ago, now, 7),
        Some(10),
        "(a) manual only, 10 days back: hint with 10 days"
    );
    assert_eq!(
        manual_only_unsaved_days(
            &Schedule::Daily {
                time: TimeOfDay::NOON,
            },
            ten_days_ago,
            now,
            7,
        ),
        None,
        "(b) a scheduled backup is overdue or not, it gets no manual-only hint"
    );
    assert_eq!(
        manual_only_unsaved_days(&Schedule::ManualOnly, Some(now - Duration::days(6)), now, 7),
        None,
        "6 days back is below the threshold of 7"
    );
    assert_eq!(
        manual_only_unsaved_days(&Schedule::ManualOnly, None, now, 7),
        None,
        "never backed up: no last success to measure from"
    );
}

/// AC-M6-43-5 (a), (b): the threshold defaults to 7 days, is written to `config.toml`, read
/// back, defaults to 7 when an older file lacks it, and 0 is rejected.
#[test]
fn ac_m6_43_5_config_reads_and_writes_threshold() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let path = tmp.path().join("config.toml");
    assert_eq!(DEFAULT_MANUAL_ONLY_HINT_DAYS, 7, "(a) default 7 days");
    assert_eq!(
        AppConfig::default().manual_only_hint_days,
        7,
        "(a) a new configuration starts with 7 days"
    );

    let cfg = AppConfig {
        manual_only_hint_days: 3,
        ..AppConfig::default()
    };
    save_config(&path, &cfg).expect("save");
    let text = fs::read_to_string(&path).expect("read config.toml");
    assert!(
        text.contains("manual_only_hint_days = 3"),
        "(b) stored in config.toml: {text}"
    );
    let loaded = load_optional_config(&path)
        .expect("load")
        .expect("config exists");
    assert_eq!(loaded.manual_only_hint_days, 3, "(b) read back");

    let older = text.replace("manual_only_hint_days = 3\n", "");
    fs::write(&path, older).expect("write older config");
    let loaded = load_optional_config(&path)
        .expect("load older")
        .expect("config exists");
    assert_eq!(
        loaded.manual_only_hint_days, 7,
        "(a) a file without the field reads as 7 days"
    );

    let zero = AppConfig {
        manual_only_hint_days: 0,
        ..AppConfig::default()
    };
    assert!(zero.validate().is_err(), "0 days is rejected");
}

/// AC-M6-43-5 (c): the check of AC-M6-43-2 uses the configured threshold: with 3 days the hint
/// comes after 3 days, not before.
#[test]
fn ac_m6_43_5_check_uses_threshold() {
    let clock = clock();
    let last = Some(clock.now_utc());
    clock.advance(std::time::Duration::from_hours(2 * 24 + 23));
    assert_eq!(
        manual_only_unsaved_days(&Schedule::ManualOnly, last, clock.now_utc(), 3),
        None,
        "(c) just under 3 days: no hint yet"
    );
    clock.advance(std::time::Duration::from_secs(3600));
    assert_eq!(
        manual_only_unsaved_days(&Schedule::ManualOnly, last, clock.now_utc(), 3),
        Some(3),
        "(c) after 3 days: hint with 3 days"
    );
    assert_eq!(
        manual_only_unsaved_days(&Schedule::ManualOnly, last, clock.now_utc(), 7),
        None,
        "(c) the default 7 days would not hint yet"
    );
}
