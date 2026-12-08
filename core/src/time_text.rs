// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Points in time as cards, lists and the tray show them: today, tomorrow and yesterday by
//! name with the time, other days with the date in the locale's format; the exact date for
//! tooltips. `now` comes from the caller's [`crate::clock::Clock`] (the daemon's clock), so
//! daemon and GUI name the same day for the same moment.

use crate::schedule::scheduler::{TimezoneSpec, format_local_hhmm};
use jiff::Timestamp;
pub use jiff::civil::Date;
use kestic_i18n::messages::{
    Message, NearDay, near_day_message, near_day_time_message, next_backup_message,
};
use time::OffsetDateTime;

/// How long a date is written in the locale: short («02.12.26», «12/2/26») or long with the
/// weekday and month names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateLength {
    Short,
    Long,
}

/// What a caller supplies to turn a point in time into a text: its translation and the date
/// format of its locale.
pub trait TimeFormat {
    /// `message` in the UI language.
    fn tr(&self, message: &Message) -> String;
    /// `date` in the date format of the locale.
    fn date(&self, date: Date, length: DateLength) -> String;
}

/// The local calendar day of `ts` in `tz`.
pub fn local_date(ts: OffsetDateTime, tz: &TimezoneSpec) -> Option<Date> {
    let instant = Timestamp::from_second(ts.unix_timestamp()).ok()?;
    Some(tz.resolve().to_datetime(instant).date())
}

/// The day of `ts` named relative to the day of `now`, when it is one day apart or less.
fn near_day(ts: OffsetDateTime, now: OffsetDateTime, tz: &TimezoneSpec) -> Option<NearDay> {
    let date = local_date(ts, tz)?;
    let today = local_date(now, tz)?;
    if date == today {
        Some(NearDay::Today)
    } else if today.yesterday().ok() == Some(date) {
        Some(NearDay::Yesterday)
    } else if today.tomorrow().ok() == Some(date) {
        Some(NearDay::Tomorrow)
    } else {
        None
    }
}

/// `ts` as «today 12:00», «tomorrow 12:00», «yesterday 12:00», or the short locale date with the
/// time on any other day.
pub fn point_in_time(
    ts: OffsetDateTime,
    now: OffsetDateTime,
    tz: &TimezoneSpec,
    f: &dyn TimeFormat,
) -> String {
    let time = format_local_hhmm(ts, tz);
    match near_day(ts, now, tz) {
        Some(day) => f.tr(&near_day_time_message(day, &time)),
        None => date_with_time(ts, tz, DateLength::Short, f),
    }
}

/// A time within a sentence («until 15:00», «next attempt at 15:00»): only the time today,
/// otherwise as [`point_in_time`] («tomorrow 15:00» or the short locale date with the time).
pub fn slot_time(
    ts: OffsetDateTime,
    now: OffsetDateTime,
    tz: &TimezoneSpec,
    f: &dyn TimeFormat,
) -> String {
    match near_day(ts, now, tz) {
        Some(NearDay::Today) => format_local_hhmm(ts, tz),
        _ => point_in_time(ts, now, tz, f),
    }
}

/// `ts` exactly, for a tooltip: the long locale date with the time.
pub fn exact_time(ts: OffsetDateTime, tz: &TimezoneSpec, f: &dyn TimeFormat) -> String {
    date_with_time(ts, tz, DateLength::Long, f)
}

/// `ts` in a list: the short locale date with the time.
pub fn list_time(ts: OffsetDateTime, tz: &TimezoneSpec, f: &dyn TimeFormat) -> String {
    date_with_time(ts, tz, DateLength::Short, f)
}

fn date_with_time(
    ts: OffsetDateTime,
    tz: &TimezoneSpec,
    length: DateLength,
    f: &dyn TimeFormat,
) -> String {
    let time = format_local_hhmm(ts, tz);
    match local_date(ts, tz) {
        Some(date) => format!("{} {time}", f.date(date, length)),
        None => time,
    }
}

/// The heading of the rows of one day: «Today», «Yesterday», «Tomorrow» or the short locale
/// date.
pub fn day_heading(
    ts: OffsetDateTime,
    now: OffsetDateTime,
    tz: &TimezoneSpec,
    f: &dyn TimeFormat,
) -> String {
    match (near_day(ts, now, tz), local_date(ts, tz)) {
        (Some(day), _) => f.tr(&near_day_message(day)),
        (None, Some(date)) => f.date(date, DateLength::Short),
        (None, None) => String::new(),
    }
}

/// «Next backup: tomorrow 12:00»: the same text on the card, in the backup's rows and in the
/// tray.
pub fn next_backup_text(
    ts: OffsetDateTime,
    now: OffsetDateTime,
    tz: &TimezoneSpec,
    f: &dyn TimeFormat,
) -> String {
    f.tr(&next_backup_message(&point_in_time(ts, now, tz, f)))
}
