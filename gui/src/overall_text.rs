// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Overview headline and subtitle and the other code-based status texts, built in the GUI
//! locale from the language-independent DTO codes via the shared mapping in
//! `kestic_i18n::messages`; the DTOs carry no daemon-language texts.

use crate::i18n::{i18n, i18np, tr};
use crate::time_texts::{daemon_now, format_day_time};
use kestic_daemon::dbus_api::{
    BackupAvailabilityDto, BackupSummaryDto, DaemonStateDto, blocking_message,
};
use kestic_i18n::codes::{ErrorKind, PendingReasonCode};
use kestic_i18n::messages::{
    all_backed_up_message, maintenance_running_message, overall_headline as headline_message,
};

/// Headline for the status card (priority order of the overall status, `kestic_i18n::messages::overall_headline`).
pub fn overall_headline(state: &DaemonStateDto) -> String {
    let o = &state.overall;
    let active = o.active_run_info();
    let message = headline_message(
        &o.counts(state.backups.len()),
        active.as_ref(),
        blocking_message(state.blocking.as_ref(), &state.restic_status),
    );
    if message == all_backed_up_message()
        && let Some(text) = all_backed_up_headline(&state.backups, daemon_now(state))
    {
        return text;
    }
    tr(&message)
}

/// «All data backed up · last today 12:00»: the headline when every backup is backed up, with
/// the oldest of their last successes; `None` while a backup has no last success.
pub fn all_backed_up_headline(
    backups: &[BackupSummaryDto],
    now: time::OffsetDateTime,
) -> Option<String> {
    let mut oldest: Option<i64> = None;
    for b in backups {
        let ts = b.last_success_at_unix?;
        oldest = Some(oldest.map_or(ts, |o| o.min(ts)));
    }
    let oldest = time::OffsetDateTime::from_unix_timestamp(oldest?).ok()?;
    Some(i18n("All data backed up · last %1").subs(&[&format_day_time(oldest, now)]))
}

/// Subtitle while a run is active next to failed/overdue backups.
pub fn overall_subtitle(state: &DaemonStateDto) -> String {
    let o = &state.overall;
    let active = o.active_run_info();
    kestic_i18n::messages::overall_subtitle(&o.counts(state.backups.len()), active.as_ref())
        .map_or_default(|m| tr(&m))
}

/// Whether the last run failed in a way only the user can fix; «Back Up All Now» skips such a
/// backup but starts one whose last run failed for a passing cause.
fn has_permanent_error(b: &BackupSummaryDto) -> bool {
    b.has_error
        && matches!(
            b.error_kind,
            Some(
                ErrorKind::WrongPassword
                    | ErrorKind::RepoMissing
                    | ErrorKind::AuthFailed
                    | ErrorKind::HostKeyUnknown
                    | ErrorKind::HostKeyChanged
            )
        )
}

/// The hint shown before «Back Up All Now» when it cannot start every backup right now (source
/// and destination available, no permanent error, run conditions met); empty when it can.
pub fn back_up_all_hint(state: &DaemonStateDto) -> String {
    back_up_all_hint_for(&state.backups)
}

fn back_up_all_hint_for(backups: &[BackupSummaryDto]) -> String {
    let total = backups.len();
    let startable = backups
        .iter()
        .filter(|b| {
            b.availability.available && !has_permanent_error(b) && !b.has_unmet_run_condition
        })
        .count();
    if total > 0 && startable < total {
        i18np(
            "Only %2 of %1 backup can start now.",
            "Only %2 of %1 backups can start now.",
            total,
            &[&startable.to_string()],
        )
    } else {
        String::new()
    }
}

/// Maintenance state line of a destination (detail page): running, or why due maintenance
/// waits (`maintenance_pending_reason`), in the GUI locale.
pub fn maintenance_status_line(
    running: bool,
    pending: Option<PendingReasonCode>,
    retry_at_unix: Option<i64>,
    now: time::OffsetDateTime,
) -> String {
    if running {
        return tr(&maintenance_running_message());
    }
    pending
        .map_or_default(|code| crate::status_texts::pending_reason_line(code, retry_at_unix, now))
}

/// Blocking-state text in the GUI locale from `BlockingStateDto.kind` and the
/// `ResticStatusDto` parameters.
pub fn localized_blocking_message(state: &DaemonStateDto) -> String {
    blocking_message(state.blocking.as_ref(), &state.restic_status).map_or_default(|m| tr(&m))
}

/// Availability reason shown next to «Back Up Now» in the GUI locale.
pub fn localized_availability_reason(avail: &BackupAvailabilityDto) -> String {
    avail
        .blocked_reason
        .map_or_default(|reason| tr(&reason.message(avail.source_status)))
}

#[cfg(test)]
#[path = "overall_text_tests.rs"]
mod s43_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn running_maintenance_uses_maintenance_wording() {
        let now = time::macros::datetime!(2026-12-06 11:00:00 UTC);
        assert_eq!(
            maintenance_status_line(true, None, None, now),
            "Maintenance running"
        );
        assert_eq!(
            maintenance_status_line(false, Some(PendingReasonCode::OnBattery), None, now),
            "Waiting: AC power"
        );
        assert_eq!(
            maintenance_status_line(false, Some(PendingReasonCode::Metered), None, now),
            "Waiting: unmetered connection"
        );
        assert_eq!(maintenance_status_line(false, None, None, now), "");
    }
}
