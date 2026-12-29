// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Overall status, active run, pause, and interruption messages.

use super::types::{Message, i18n_noop, i18np_noop, rounded_percent};
use crate::codes::{
    InterruptionReason, OverallStatusKind, RunKindCode, RunProgressPhase, ServiceErrorCode,
    code_enum,
};

/// «Schedules paused» (overview, tray).
pub fn schedules_paused_message() -> Message {
    Message::new(i18n_noop("Schedules paused"))
}

/// «No backups configured yet» (overview, tray, backup list).
fn no_backups_message() -> Message {
    Message::new(i18n_noop("No backups configured yet"))
}

/// «Not backed up yet» (overview, backup card).
pub fn not_backed_up_message() -> Message {
    Message::new(i18n_noop("Not backed up yet"))
}

/// «All data backed up» (overview, tray).
pub fn all_backed_up_message() -> Message {
    Message::new(i18n_noop("All data backed up"))
}

/// Maintenance of a destination is running right now (status line, tray).
pub fn maintaining_message(destination_name: &str) -> Message {
    Message::with_args(i18n_noop("Maintaining %1"), &[destination_name])
}

/// Maintenance is running, without naming the destination.
pub fn maintenance_running_message() -> Message {
    Message::new(i18n_noop("Maintenance running"))
}

/// Name shown for a destination that no longer exists (run history).
pub fn deleted_destination_message() -> Message {
    Message::new(i18n_noop("Deleted destination"))
}

/// A run stopped because the computer went to sleep (run history, backup card).
pub fn interrupted_by_sleep_message() -> Message {
    Message::new(i18n_noop("Interrupted by system sleep"))
}

/// Summary of a run the daemon stopped because it was ended itself (logout, shutdown).
pub fn interrupted_by_stop_message() -> Message {
    Message::new(i18n_noop("Interrupted because Kestic was stopped"))
}

impl InterruptionReason {
    /// Localized status line of a run stopped by the daemon (backup card, restore banner, run
    /// history).
    pub fn message(self) -> Message {
        match self {
            Self::Sleep => interrupted_by_sleep_message(),
            Self::Stop => interrupted_by_stop_message(),
        }
    }
}

/// Pause line: `since` and `until` are already formatted times.
pub fn pause_message(since: &str, until: Option<&str>) -> Message {
    match until {
        Some(until) => Message::with_args(i18n_noop("Paused since %1 (until %2)"), &[since, until]),
        None => Message::with_args(i18n_noop("Paused since %1"), &[since]),
    }
}

code_enum! {
    /// UI labels that both the tray (daemon) and the window (GUI) show. QML asks for them by
    /// code (`Texts.label("back_up_now")`).
    Label {
        BackUpNow => "back_up_now",
        PauseSchedules => "pause_schedules",
        ResumeSchedules => "resume_schedules",
        AllBackups => "all_backups",
        PauseOneHour => "pause_one_hour",
        PauseThreeHours => "pause_three_hours",
        PauseUntilTomorrow => "pause_until_tomorrow",
        PauseUntilResume => "pause_until_resume",
        NoBackups => "no_backups",
        AllBackedUp => "all_data_backed_up",
        /// A destination with backups cannot be removed (same text as the `InUse` error).
        RemoveBackupsFirst => "remove_backups_first",
        /// Opens a detail: in the window and on a notification.
        Details => "details",
        /// Starts a backup again: in the window and on a notification.
        Retry => "retry",
        /// Label for a local folder (GUI forms, restore target and Plasma JobView).
        Folder => "folder",
        /// Action on a removable-drive completion notification.
        SafelyRemove => "safely_remove",
    }
}

impl Label {
    pub fn message(self) -> Message {
        match self {
            Self::BackUpNow => Message::new(i18n_noop("Back Up Now")),
            Self::PauseSchedules => Message::new(i18n_noop("Pause Schedules")),
            Self::ResumeSchedules => Message::new(i18n_noop("Resume Schedules")),
            Self::AllBackups => Message::new(i18n_noop("All Backups")),
            Self::PauseOneHour => Message::new(i18n_noop("1 Hour")),
            Self::PauseThreeHours => Message::new(i18n_noop("3 Hours")),
            Self::PauseUntilTomorrow => Message::new(i18n_noop("Until Tomorrow")),
            Self::PauseUntilResume => Message::new(i18n_noop("Until I Resume")),
            Self::NoBackups => no_backups_message(),
            Self::AllBackedUp => all_backed_up_message(),
            Self::RemoveBackupsFirst => ServiceErrorCode::InUse.message(),
            Self::Details => Message::new(i18n_noop("Details")),
            Self::Retry => Message::new(i18n_noop("Retry")),
            Self::Folder => Message::new(i18n_noop("Folder")),
            Self::SafelyRemove => Message::new(i18n_noop("Safely Remove")),
        }
    }
}

/// The active run as shown in headline, tray and subtitle.
#[derive(Debug, Clone, Copy)]
pub struct ActiveRunInfo<'a> {
    /// Backup name, or destination name for maintenance and for a restore without backup.
    pub name: &'a str,
    pub kind: RunKindCode,
    /// While `Scanning` there is no percentage (restic is still finding files).
    pub phase: RunProgressPhase,
    pub percent_done: f64,
    /// Per-file errors reported by restic on stderr so far during the run.
    pub errors: u64,
}

/// «%1 error» / «%1 errors» for appending to a backup status line.
pub fn error_count_message(errors: u64) -> Message {
    Message::plural(i18np_noop("%1 error", "%1 errors"), errors)
}

/// «‹Backup›: backing up · n%», while restic still finds files «‹Backup›: backing up · looking
/// through files», «Maintaining ‹Destination›» or «‹Backup›: restoring · n%» (glossary:
/// Wartung, Dateien durchsehen, Wiederherstellen). Appends the live error count when `errors > 0`.
pub fn active_run_message(run: &ActiveRunInfo<'_>) -> Message {
    match run.kind {
        RunKindCode::Maintenance => return maintaining_message(run.name),
        RunKindCode::Restore => {
            if run.errors > 0 {
                return match run.phase {
                    RunProgressPhase::Scanning => Message::plural_with_args(
                        i18np_noop("%2: restoring · %1 error", "%2: restoring · %1 errors"),
                        run.errors,
                        &[run.name],
                    ),
                    RunProgressPhase::ScanFinished => Message::plural_with_args(
                        i18np_noop(
                            "%2: restoring · %3 · %1 error",
                            "%2: restoring · %3 · %1 errors",
                        ),
                        run.errors,
                        &[run.name],
                    )
                    .with_percent(rounded_percent(run.percent_done)),
                };
            }
            return match run.phase {
                RunProgressPhase::Scanning => {
                    Message::with_args(i18n_noop("%1: restoring"), &[run.name])
                }
                RunProgressPhase::ScanFinished => {
                    Message::with_args(i18n_noop("%1: restoring · %2"), &[run.name])
                        .with_percent(rounded_percent(run.percent_done))
                }
            };
        }
        RunKindCode::Backup | RunKindCode::Meta => {}
    }
    if run.errors > 0 {
        return match run.phase {
            RunProgressPhase::Scanning => Message::plural_with_args(
                i18np_noop(
                    "%2: backing up · looking through files · %1 error",
                    "%2: backing up · looking through files · %1 errors",
                ),
                run.errors,
                &[run.name],
            ),
            RunProgressPhase::ScanFinished => Message::plural_with_args(
                i18np_noop(
                    "%2: backing up · %3 · %1 error",
                    "%2: backing up · %3 · %1 errors",
                ),
                run.errors,
                &[run.name],
            )
            .with_percent(rounded_percent(run.percent_done)),
        };
    }
    match run.phase {
        RunProgressPhase::Scanning => Message::with_args(
            i18n_noop("%1: backing up · looking through files"),
            &[run.name],
        ),
        RunProgressPhase::ScanFinished => {
            Message::with_args(i18n_noop("%1: backing up · %2"), &[run.name])
                .with_percent(rounded_percent(run.percent_done))
        }
    }
}

/// Counts behind the overall status (`OverallStatusDto`).
#[derive(Debug, Clone, Copy)]
pub struct OverallCounts {
    pub kind: OverallStatusKind,
    pub failed: usize,
    pub overdue: usize,
    pub destination_problems: usize,
    pub warning: usize,
    pub waiting: usize,
    pub backups: usize,
    /// Schedules paused globally.
    pub paused: bool,
}

/// Headline of the overall status (priority: blocked, failed, overdue, destination problems,
/// warning, running, waiting, paused, empty, interrupted, cancelled, never run, ok) for overview
/// and tray.
pub fn overall_headline(
    counts: &OverallCounts,
    active: Option<&ActiveRunInfo<'_>>,
    blocking: Option<Message>,
) -> Message {
    let n = |c: usize| c.to_string();
    if let Some(blocking) = blocking {
        return blocking;
    }
    if counts.failed > 0 {
        return match counts.failed {
            1 => Message::new(i18n_noop("1 backup failed")),
            c => Message::with_args(i18n_noop("%1 backups failed"), &[&n(c)]),
        };
    }
    if counts.overdue > 0 {
        return match counts.overdue {
            1 => Message::new(i18n_noop("1 backup overdue")),
            c => Message::with_args(i18n_noop("%1 backups overdue"), &[&n(c)]),
        };
    }
    if counts.destination_problems > 0 {
        return match counts.destination_problems {
            1 => Message::new(i18n_noop("1 destination has a problem")),
            c => Message::with_args(i18n_noop("%1 destinations have a problem"), &[&n(c)]),
        };
    }
    // A warning need not come from a run (a snapshot missing from the destination), so the
    // headline names no run; the card says what it is.
    if counts.warning > 0 {
        return match counts.warning {
            1 => Message::new(i18n_noop("1 backup needs attention")),
            c => Message::with_args(i18n_noop("%1 backups need attention"), &[&n(c)]),
        };
    }
    if let Some(active) = active {
        return active_run_message(active);
    }
    if counts.waiting > 0 {
        return waiting_headline(counts);
    }
    if counts.paused || counts.kind == OverallStatusKind::Paused {
        return schedules_paused_message();
    }
    if counts.backups == 0 {
        return no_backups_message();
    }
    match counts.kind {
        OverallStatusKind::Interrupted => Message::new(i18n_noop("Last run interrupted")),
        OverallStatusKind::Cancelled => Message::new(i18n_noop("Last run cancelled")),
        OverallStatusKind::NeverRun => not_backed_up_message(),
        _ => all_backed_up_message(),
    }
}

fn waiting_headline(counts: &OverallCounts) -> Message {
    let waiting = counts.waiting.to_string();
    match (counts.paused, counts.waiting) {
        (true, 1) => Message::new(i18n_noop("Schedules paused · 1 backup waiting")),
        (true, _) => Message::with_args(
            i18n_noop("Schedules paused · %1 backups waiting"),
            &[&waiting],
        ),
        (false, 1) => Message::new(i18n_noop("1 backup waiting")),
        (false, _) => Message::with_args(
            i18n_noop("%1 of %2 backups waiting"),
            &[&waiting, &counts.backups.to_string()],
        ),
    }
}

/// Subtitle while a run is active next to failed/overdue backups or destination problems
/// (the headline names those); `None` otherwise.
pub fn overall_subtitle(
    counts: &OverallCounts,
    active: Option<&ActiveRunInfo<'_>>,
) -> Option<Message> {
    let active = active?;
    if counts.failed == 0 && counts.overdue == 0 && counts.destination_problems == 0 {
        return None;
    }
    if active.kind != RunKindCode::Backup {
        return Some(active_run_message(active));
    }
    if active.errors > 0 {
        return Some(match active.phase {
            RunProgressPhase::Scanning => Message::plural_with_args(
                i18np_noop(
                    "Currently running: %2 · %1 error",
                    "Currently running: %2 · %1 errors",
                ),
                active.errors,
                &[active.name],
            ),
            RunProgressPhase::ScanFinished => Message::plural_with_args(
                i18np_noop(
                    "Currently running: %2 (%3) · %1 error",
                    "Currently running: %2 (%3) · %1 errors",
                ),
                active.errors,
                &[active.name],
            )
            .with_percent(rounded_percent(active.percent_done)),
        });
    }
    Some(match active.phase {
        RunProgressPhase::Scanning => {
            Message::with_args(i18n_noop("Currently running: %1"), &[active.name])
        }
        RunProgressPhase::ScanFinished => {
            Message::with_args(i18n_noop("Currently running: %1 (%2)"), &[active.name])
                .with_percent(rounded_percent(active.percent_done))
        }
    })
}
