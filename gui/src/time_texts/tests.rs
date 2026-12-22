// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests of `time_texts`: the date format comes from `QLocale`. `QLocale` reads the locale
//! once from the environment, so each locale runs in a child process of this test binary.

use super::*;
use time::macros::datetime;

const CHILD: &str = "KESTIC_TEST_TIME_TEXTS_CHILD";

/// Runs the test `name` of this binary again with `LC_ALL=locale` and `TZ=Europe/Zurich`.
fn run_child(name: &str, locale: &str) {
    let exe = std::env::current_exe().expect("test binary");
    let output = std::process::Command::new(exe)
        .args(["--exact", name, "--nocapture", "--test-threads=1"])
        .env(CHILD, locale)
        .env("LC_ALL", locale)
        .env("LANGUAGE", "en")
        .env("TZ", "Europe/Zurich")
        .output()
        .expect("child test");
    assert!(
        output.status.success(),
        "child with {locale} failed: {}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// 2026-12-02 10:30 in Zurich.
const NOW: OffsetDateTime = datetime!(2026-12-02 09:30:00 UTC);
/// 2026-12-06 12:00 in Zurich, four days after [`NOW`].
const LATER: OffsetDateTime = datetime!(2026-12-06 11:00:00 UTC);

/// AC-M6-40-7 (a), US English locale: a day further than tomorrow shows the short date of the
/// locale with the time; the tooltip the long date with the time.
#[test]
fn ac_m6_40_7_a_date_follows_qlocale_en_us() {
    if std::env::var_os(CHILD).is_none() {
        run_child(
            "time_texts::tests::ac_m6_40_7_a_date_follows_qlocale_en_us",
            "en_US.UTF-8",
        );
        return;
    }
    assert_eq!(format_day_time(LATER, NOW), "12/6/26 12:00", "(a) card");
    assert_eq!(format_datetime_display(LATER), "12/6/26 12:00", "(a) list");
    assert_eq!(
        format_exact_time(LATER),
        "Sunday, December 6, 2026 12:00",
        "(a) tooltip"
    );
}

/// AC-M6-40-7 (a), Swiss German locale: the same moments in the date format of `de_CH`.
#[test]
fn ac_m6_40_7_a_date_follows_qlocale_de_ch() {
    if std::env::var_os(CHILD).is_none() {
        run_child(
            "time_texts::tests::ac_m6_40_7_a_date_follows_qlocale_de_ch",
            "de_CH.UTF-8",
        );
        return;
    }
    assert_eq!(format_day_time(LATER, NOW), "06.12.26 12:00", "(a) card");
    assert_eq!(format_datetime_display(LATER), "06.12.26 12:00", "(a) list");
    assert_eq!(
        format_exact_time(LATER),
        "Sonntag, 6. Dezember 2026 12:00",
        "(a) tooltip"
    );
}

/// AC-M6-40-7 (b), production wiring: the daemon in this process writes dates with the GUI's
/// `QLocale` format, so the tray names a backup four days ahead like the card.
#[test]
fn ac_m6_40_7_b_daemon_dates_follow_qlocale() {
    if std::env::var_os(CHILD).is_none() {
        run_child(
            "time_texts::tests::ac_m6_40_7_b_daemon_dates_follow_qlocale",
            "de_CH.UTF-8",
        );
        return;
    }
    let _translator_guard = crate::install_daemon_ki18n();
    let daemon = &kestic_daemon::i18n::DaemonTimeFormat;
    assert_eq!(
        daemon.date(CivilDate::constant(2026, 12, 6), DateLength::Short),
        "06.12.26",
        "(b) the daemon's short date"
    );
    let tray = time_text::next_backup_text(LATER, NOW, &TimezoneSpec::System, daemon);
    assert_eq!(
        tray,
        format_next_backup_unix(Some(LATER.unix_timestamp()), NOW),
        "(b) tray and card"
    );
}

#[cfg(feature = "test-harness")]
#[test]
fn ac_m7_509_1_parse_test_now_and_current_now() {
    assert_eq!(
        parse_test_now("2026-11-16T12:00:00Z").expect("rfc3339"),
        datetime!(2026-11-16 12:00:00 UTC)
    );
    assert_eq!(
        parse_test_now("1794830400").expect("unix"),
        datetime!(2026-11-16 12:00:00 UTC)
    );
    assert!(parse_test_now("not-a-timestamp").is_err());
}
