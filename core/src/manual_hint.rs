// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The hint on a backup that runs only on request and has not been backed up for a while.
//! Such a backup is never overdue: it has no schedule a run could miss.

use crate::model::Schedule;
use time::OffsetDateTime;

/// Days after the last success of a manual-only backup before its card says so.
pub const DEFAULT_MANUAL_ONLY_HINT_DAYS: u32 = 7;

/// Whole days since `last_success` of a backup with `schedule`, once at least `hint_days` have
/// passed. `None` for a scheduled backup, for one that never succeeded and for one backed up
/// more recently.
pub fn manual_only_unsaved_days(
    schedule: &Schedule,
    last_success: Option<OffsetDateTime>,
    now: OffsetDateTime,
    hint_days: u32,
) -> Option<u32> {
    if !matches!(schedule, Schedule::ManualOnly) {
        return None;
    }
    let days = (now - last_success?).whole_days();
    let days = u32::try_from(days).ok()?;
    (days >= hint_days).then_some(days)
}
