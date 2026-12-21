// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Dates and times as the GUI shows them: in the local time zone, relative to the daemon's
//! clock where one is known.

use crate::i18n::tr;
use crate::qt_bridge::ffi;
use crate::state_cache::shared_state;
use kestic_core::clock::{Clock, SystemClock};
use kestic_core::schedule::scheduler::TimezoneSpec;
use kestic_core::sync::LockUnpoisoned;
use kestic_core::time_text::{self, Date as CivilDate, DateLength, TimeFormat};
use kestic_daemon::dbus_api::DaemonStateDto;
use kestic_i18n::messages::Message;
use time::{Date, OffsetDateTime};

/// `ts` in the local time zone; unchanged when the shifted time is out of range (a time at the
/// very end of year 9999, as a foreign snapshot may carry).
pub(crate) fn to_local(ts: OffsetDateTime) -> OffsetDateTime {
    let offset_secs = ffi::local_offset_seconds(ts.unix_timestamp());
    let offset = time::UtcOffset::from_whole_seconds(offset_secs).unwrap_or_else(|_| ts.offset());
    to_offset_or_keep(ts, offset)
}

/// `ts` at `offset`, or `ts` unchanged when that leaves the representable range.
pub(crate) fn to_offset_or_keep(ts: OffsetDateTime, offset: time::UtcOffset) -> OffsetDateTime {
    ts.checked_to_offset(offset).unwrap_or(ts)
}

/// `date` as `YYYY-MM-DD`.
fn iso_date(date: Date) -> String {
    format!(
        "{:04}-{:02}-{:02}",
        date.year(),
        date.month() as u8,
        date.day()
    )
}

/// Points in time in the GUI language and the date format of `QLocale`.
pub(crate) struct GuiTimeFormat;

impl TimeFormat for GuiTimeFormat {
    fn tr(&self, message: &Message) -> String {
        tr(message)
    }

    fn date(&self, date: CivilDate, length: DateLength) -> String {
        ffi::format_date(
            i32::from(date.year()),
            i32::from(date.month()),
            i32::from(date.day()),
            length == DateLength::Long,
        )
    }
}

/// «Today», «Yesterday», «Tomorrow» or the short locale date: the heading of one day's rows.
pub(crate) fn format_day_group(ts: OffsetDateTime, now: OffsetDateTime) -> String {
    time_text::day_heading(ts, now, &TimezoneSpec::System, &GuiTimeFormat)
}

/// «today 12:00», «tomorrow 12:00», «yesterday 12:00» or the short locale date with the time.
pub(crate) fn format_day_time(ts: OffsetDateTime, now: OffsetDateTime) -> String {
    time_text::point_in_time(ts, now, &TimezoneSpec::System, &GuiTimeFormat)
}

/// [`format_day_time`] of a Unix time; empty without one.
pub(crate) fn format_day_time_unix(unix: Option<i64>, now: OffsetDateTime) -> String {
    unix.and_then(|t| OffsetDateTime::from_unix_timestamp(t).ok())
        .map_or_else(String::new, |ts| format_day_time(ts, now))
}

/// «Next backup: tomorrow 12:00», the text the tray shows too; empty without a time.
pub(crate) fn format_next_backup_unix(unix: Option<i64>, now: OffsetDateTime) -> String {
    unix.and_then(|t| OffsetDateTime::from_unix_timestamp(t).ok())
        .map_or_else(String::new, |ts| {
            time_text::next_backup_text(ts, now, &TimezoneSpec::System, &GuiTimeFormat)
        })
}

/// The local day of `ts` in the short date format of the locale.
pub(crate) fn format_short_date(ts: OffsetDateTime) -> String {
    time_text::local_date(ts, &TimezoneSpec::System)
        .map_or_default(|date| GuiTimeFormat.date(date, DateLength::Short))
}

/// The exact point in time for a tooltip: the long locale date with the time.
pub(crate) fn format_exact_time(ts: OffsetDateTime) -> String {
    time_text::exact_time(ts, &TimezoneSpec::System, &GuiTimeFormat)
}

/// [`format_exact_time`] of a Unix time; empty without one.
pub(crate) fn format_exact_unix(unix: Option<i64>) -> String {
    unix.and_then(|t| OffsetDateTime::from_unix_timestamp(t).ok())
        .map_or_else(String::new, format_exact_time)
}

pub(crate) fn format_time_short(ts: OffsetDateTime) -> String {
    let local = to_local(ts);
    format!("{:02}:{:02}", local.hour(), local.minute())
}

/// `ts` as local `HH:MM:SS`.
pub(crate) fn format_time_seconds(ts: OffsetDateTime) -> String {
    let local = to_local(ts);
    format!(
        "{:02}:{:02}:{:02}",
        local.hour(),
        local.minute(),
        local.second()
    )
}

/// `ts` in a list: the short locale date with the time.
pub(crate) fn format_datetime_display(ts: OffsetDateTime) -> String {
    time_text::list_time(ts, &TimezoneSpec::System, &GuiTimeFormat)
}

#[cfg(feature = "test-harness")]
pub(crate) fn parse_test_now(raw: &str) -> Result<OffsetDateTime, String> {
    use time::UtcOffset;
    use time::format_description::well_known::Rfc3339;

    if let Ok(dt) = OffsetDateTime::parse(raw, &Rfc3339) {
        return Ok(dt.to_offset(UtcOffset::UTC));
    }
    if let Ok(secs) = raw.parse::<i64>()
        && let Ok(dt) = OffsetDateTime::from_unix_timestamp(secs)
    {
        return Ok(dt);
    }
    Err(format!(
        "expected RFC 3339 timestamp or unix seconds, got '{raw}'"
    ))
}

pub(crate) fn current_now() -> OffsetDateTime {
    #[cfg(feature = "test-harness")]
    if let Some(raw) = std::env::var("KESTIC_TEST_NOW")
        .ok()
        .filter(|v| !v.is_empty())
        && let Ok(dt) = parse_test_now(&raw)
    {
        return dt;
    }
    SystemClock.now_utc()
}

pub(crate) fn daemon_now(state: &DaemonStateDto) -> OffsetDateTime {
    OffsetDateTime::from_unix_timestamp(state.overall.now_unix).unwrap_or_else(|_| current_now())
}

pub(crate) fn cached_daemon_now() -> OffsetDateTime {
    let guard = shared_state().lock_unpoisoned();
    guard.state.as_ref().map_or_else(current_now, daemon_now)
}

pub(crate) fn cached_today_iso_date() -> String {
    iso_date(to_local(cached_daemon_now()).date())
}

#[cfg(test)]
mod tests;
