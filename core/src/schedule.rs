// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Schedules: the slots they produce and the fields of their editor.

pub mod form;
pub mod scheduler;
pub mod types;

pub(crate) use types::DEFAULT_OVERDUE_THRESHOLD;
pub use types::{
    EVERY_N_DAYS_RANGE, EVERY_N_HOURS_RANGE, NthWeekday, RunConditions, Schedule, TimeOfDay,
    Weekday,
};
