// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S40d (`AC-M6-40-7`): points in time on cards, in lists and in the tray, with a fake clock,
//! in English and German (the German texts from `po/de/kestic.po`). The date format of the locale
//! is the caller's (`QLocale`, checked in the GUI's unit tests); here a stand-in marks where it
//! goes.

use jiff::civil::Date;
use kestic_core::clock::{Clock, FakeClock};
use kestic_core::schedule::scheduler::TimezoneSpec;
use kestic_core::time_text::{
    DateLength, TimeFormat, day_heading, exact_time, list_time, next_backup_text, point_in_time,
    slot_time,
};
use kestic_i18n::messages::{Message, substitute_placeholders};
use kestic_test_support::po::{catalog, translations};
use kestic_test_support::workspace::workspace_root;
use std::collections::HashMap;
use time::OffsetDateTime;
use time::macros::datetime;

/// English or German from the catalog; the date as `<short|long:YYYY-MM-DD>`, so a test sees
/// which date and which length the text asks the locale for.
struct Format {
    german: Option<HashMap<String, String>>,
}

impl Format {
    fn english() -> Self {
        Self { german: None }
    }

    fn german() -> Self {
        Self {
            german: Some(translations(&catalog(&workspace_root()))),
        }
    }
}

impl TimeFormat for Format {
    fn tr(&self, message: &Message) -> String {
        match &self.german {
            None => message.english(),
            Some(map) => {
                let template = map
                    .get(message.msgid)
                    .unwrap_or_else(|| panic!("no German text for {:?}", message.msgid));
                substitute_placeholders(template, &message.rendered_args(|p| p.to_string()))
            }
        }
    }

    fn date(&self, date: Date, length: DateLength) -> String {
        let kind = match length {
            DateLength::Short => "short",
            DateLength::Long => "long",
        };
        format!("<{kind}:{date}>")
    }
}

fn zurich() -> TimezoneSpec {
    TimezoneSpec::Named("Europe/Zurich".to_string())
}

/// The daemon's clock at 2026-12-02 10:30 in Zurich.
fn clock() -> FakeClock {
    FakeClock::new(datetime!(2026-12-02 09:30:00 UTC))
}

fn at(ts: OffsetDateTime, f: &Format) -> String {
    point_in_time(ts, clock().now_utc(), &zurich(), f)
}

/// AC-M6-40-7 (a): a point in time today, tomorrow or yesterday is named by its day with the
/// time («tomorrow 12:00»), in English and German, local to the time zone.
#[test]
fn ac_m6_40_7_a_near_days_are_named() {
    let en = Format::english();
    let de = Format::german();
    // 12:00 in Zurich is 11:00 UTC in December.
    assert_eq!(
        at(datetime!(2026-12-03 11:00:00 UTC), &en),
        "tomorrow 12:00"
    );
    assert_eq!(at(datetime!(2026-12-03 11:00:00 UTC), &de), "morgen 12:00");
    assert_eq!(at(datetime!(2026-12-02 13:20:00 UTC), &en), "today 14:20");
    assert_eq!(at(datetime!(2026-12-02 13:20:00 UTC), &de), "heute 14:20");
    assert_eq!(
        at(datetime!(2026-12-01 11:00:00 UTC), &en),
        "yesterday 12:00"
    );
    assert_eq!(at(datetime!(2026-12-01 11:00:00 UTC), &de), "gestern 12:00");
    // 23:30 UTC on 2 December is already 3 December in Zurich.
    assert_eq!(
        at(datetime!(2026-12-02 23:30:00 UTC), &en),
        "tomorrow 00:30"
    );
}

/// AC-M6-40-7 (a): a point in time on any other day shows the short date of the locale with the
/// time, and the clock decides which day is «today».
#[test]
fn ac_m6_40_7_a_other_days_show_the_locale_date() {
    let en = Format::english();
    assert_eq!(
        at(datetime!(2026-12-04 11:00:00 UTC), &en),
        "<short:2026-12-04> 12:00"
    );
    assert_eq!(
        at(datetime!(2026-11-30 11:00:00 UTC), &en),
        "<short:2026-11-30> 12:00"
    );
    let later = clock();
    later.advance(std::time::Duration::from_hours(48));
    assert_eq!(
        point_in_time(
            datetime!(2026-12-04 11:00:00 UTC),
            later.now_utc(),
            &zurich(),
            &en
        ),
        "today 12:00"
    );
}

/// AC-M6-40-7 (a): the tooltip names the exact date in the long format of the locale; lists show
/// the short date; day headings name today, yesterday and tomorrow, else the short date.
#[test]
fn ac_m6_40_7_a_tooltip_list_and_day_heading() {
    let en = Format::english();
    let de = Format::german();
    let ts = datetime!(2026-12-03 11:00:00 UTC);
    assert_eq!(exact_time(ts, &zurich(), &en), "<long:2026-12-03> 12:00");
    assert_eq!(list_time(ts, &zurich(), &en), "<short:2026-12-03> 12:00");
    let now = clock().now_utc();
    assert_eq!(day_heading(ts, now, &zurich(), &en), "Tomorrow");
    assert_eq!(day_heading(ts, now, &zurich(), &de), "Morgen");
    assert_eq!(
        day_heading(datetime!(2026-12-01 11:00:00 UTC), now, &zurich(), &de),
        "Gestern"
    );
    assert_eq!(
        day_heading(datetime!(2026-11-20 11:00:00 UTC), now, &zurich(), &en),
        "<short:2026-11-20>"
    );
}

/// AC-M6-40-7 (b): «Next backup» is one text for card, rows and tray: «Next backup: tomorrow
/// 12:00», German «Nächstes Backup: morgen 12:00».
#[test]
fn ac_m6_40_7_b_next_backup_text() {
    let ts = datetime!(2026-12-03 11:00:00 UTC);
    let now = clock().now_utc();
    assert_eq!(
        next_backup_text(ts, now, &zurich(), &Format::english()),
        "Next backup: tomorrow 12:00"
    );
    assert_eq!(
        next_backup_text(ts, now, &zurich(), &Format::german()),
        "Nächstes Backup: morgen 12:00"
    );
}

/// AC-M6-40-7 (a): a time within a sentence (paused until, next attempt at) is only the time
/// today, «tomorrow 15:00» tomorrow and the short locale date with the time on other days.
#[test]
fn ac_m6_40_7_a_slot_times_in_sentences() {
    let now = clock().now_utc();
    let en = Format::english();
    let de = Format::german();
    assert_eq!(
        slot_time(datetime!(2026-12-02 14:00:00 UTC), now, &zurich(), &en),
        "15:00"
    );
    assert_eq!(
        slot_time(datetime!(2026-12-03 14:00:00 UTC), now, &zurich(), &en),
        "tomorrow 15:00"
    );
    assert_eq!(
        slot_time(datetime!(2026-12-03 14:00:00 UTC), now, &zurich(), &de),
        "morgen 15:00"
    );
    assert_eq!(
        slot_time(datetime!(2026-12-06 14:00:00 UTC), now, &zurich(), &en),
        "<short:2026-12-06> 15:00"
    );
}
