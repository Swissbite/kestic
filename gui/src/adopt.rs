// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Rows and texts of the page «Take Backups Over»: one row per backup the destination offers,
//! with its source on this computer, its latest snapshot and the warning for a backup another
//! computer may still run.

use crate::i18n::{i18n, i18np};
use crate::run::run_texts::run_status;
use crate::time_texts::format_day_time;
use crate::ui_texts::snapshot_count_text;
use kestic_core::adopt::adoption_warning;
use kestic_core::clock::Clock;
use kestic_core::model::{MaintenanceEntrySchedule, MaintenanceSchedule, Run, RunKind, RunStatus};
use kestic_daemon::dbus_api::{
    AdoptableBackupDto, AdoptableBackupsDto, DestinationSnapshotsDto, RepositorySummaryDto,
};
use serde::Serialize;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

/// One backup on the page, as QML shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AdoptRow {
    backup_id: String,
    name: String,
    /// «Source /old → /new», or the one path when it stays the same.
    source_text: String,
    /// «Last snapshot 3 days ago from computer ‘alt’»; empty without snapshots.
    latest_text: String,
    /// The warning for a young snapshot of another computer; empty without one.
    warning_text: String,
    snapshot_count: u64,
    /// Why the backup cannot be taken over; empty when it can.
    unreadable_text: String,
    /// The backup can be ticked: its description could be read.
    selectable: bool,
}

/// The rows of `dto`, in its order, judged on the computer `this_hostname` at `clock`.
pub(crate) fn adopt_rows(
    dto: &AdoptableBackupsDto,
    this_hostname: &str,
    clock: &dyn Clock,
) -> Vec<AdoptRow> {
    dto.backups
        .iter()
        .map(|backup| adopt_row(backup, this_hostname, clock))
        .collect()
}

fn adopt_row(backup: &AdoptableBackupDto, this_hostname: &str, clock: &dyn Clock) -> AdoptRow {
    let latest = backup
        .latest_time
        .as_deref()
        .and_then(|t| OffsetDateTime::parse(t, &Rfc3339).ok());
    let host = backup.latest_hostname.as_deref();
    let warn = adoption_warning(latest, host, this_hostname, clock);
    AdoptRow {
        backup_id: backup.backup_id.clone(),
        name: backup
            .name
            .clone()
            .unwrap_or_else(|| backup.backup_id.clone()),
        source_text: source_text(backup.source.as_deref(), backup.mapped_source.as_deref()),
        latest_text: latest.map_or_else(String::new, |ts| {
            latest_text(ts, host.unwrap_or_default(), clock.now_utc())
        }),
        warning_text: if warn { warning_text() } else { String::new() },
        snapshot_count: backup.snapshot_count,
        selectable: backup.unreadable.is_none(),
        // The daemon's reason is a technical detail in English; it goes to the daemon's log.
        unreadable_text: if backup.unreadable.is_some() {
            i18n("The description cannot be read.").to_string()
        } else {
            String::new()
        },
    }
}

/// «Source /old → /new»; one path when the source stays the same on this computer.
fn source_text(source: Option<&str>, mapped: Option<&str>) -> String {
    match (source, mapped) {
        (Some(old), Some(new)) if old != new => i18n("Source %1 → %2").subs(&[old, new]),
        (Some(path), _) | (None, Some(path)) => i18n("Source %1").subs(&[path]),
        (None, None) => String::new(),
    }
}

/// «Last snapshot 3 days ago from computer ‘alt’»: whole days, rounded down like the 7 days of
/// the warning, so a row that reads «6 days ago» warns and one that reads «7 days ago» does not.
/// Within the last day, or ahead of `now`, the point in time («today 12:00»); without a host
/// the computer is left out.
fn latest_text(latest: OffsetDateTime, host: &str, now: OffsetDateTime) -> String {
    let days = (now - latest).whole_days();
    match (days < 1, host.is_empty()) {
        (true, false) => {
            i18n("Last snapshot %1 from computer ‘%2’").subs(&[&format_day_time(latest, now), host])
        }
        (true, true) => i18n("Last snapshot %1").subs(&[&format_day_time(latest, now)]),
        (false, false) => i18np(
            "Last snapshot %1 day ago from computer ‘%2’",
            "Last snapshot %1 days ago from computer ‘%2’",
            days,
            &[host],
        ),
        (false, true) => i18np(
            "Last snapshot %1 day ago",
            "Last snapshot %1 days ago",
            days,
            &[],
        ),
    }
}

/// The warning of a backup whose latest snapshot is young and from another computer.
fn warning_text() -> String {
    i18n("Younger than 7 days and from another computer. Taking it over means: the other computer should no longer run this backup.").to_string()
}

/// The question of the confirmation dialog: «n snapshots get new IDs».
pub(crate) fn confirm_text(snapshot_count: u64) -> String {
    i18np(
        "%1 snapshot gets a new ID.",
        "%1 snapshots get new IDs.",
        snapshot_count,
        &[],
    )
}

/// «Orphaned: n backups without a description – searchable under ‘Snapshots › Orphaned’.»;
/// empty without orphaned backups.
pub(crate) fn orphaned_text(count: usize) -> String {
    if count == 0 {
        return String::new();
    }
    i18np(
        "Orphaned: %1 backup without a description – searchable under ‘Snapshots › Orphaned’.",
        "Orphaned: %1 backups without a description – searchable under ‘Snapshots › Orphaned’.",
        count,
        &[],
    )
}

/// Number of orphaned backups (not snapshots) of a destination.
pub(crate) fn orphaned_count(dto: &DestinationSnapshotsDto) -> usize {
    dto.orphaned.len()
}

/// The time of the daemon, as the rest of the window shows it.
pub(crate) struct DaemonClock(pub(crate) OffsetDateTime);

impl Clock for DaemonClock {
    fn now_utc(&self) -> OffsetDateTime {
        self.0
    }
}

/// Where taking backups over from a destination stands, as the page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AdoptProgress {
    /// The run the page waits for; empty when it waits for none.
    run_id: String,
    waiting: bool,
    /// The run ended since the page started waiting.
    ended: bool,
    ok: bool,
    /// Status of an ended run that did not end ok.
    pub(crate) error_text: String,
}

/// Whether `run` takes backups over (a metadata run without a backup of its own).
fn is_adoption(run: &Run) -> bool {
    matches!(run.kind(), RunKind::Meta { backup_id: None })
}

fn is_active(status: RunStatus) -> bool {
    matches!(status, RunStatus::Pending | RunStatus::Running)
}

/// The adoption run `run_id` of `dest_id` in `runs`. Without `run_id` the page looks for one that
/// is still active on the destination (the page opened while it runs). A run not listed yet is
/// still waited for: the state that names it comes after the call that started it.
pub(crate) fn adoption_progress(runs: &[Run], dest_id: &str, run_id: &str) -> AdoptProgress {
    let waiting = |id: &str| AdoptProgress {
        run_id: id.to_string(),
        waiting: true,
        ended: false,
        ok: false,
        error_text: String::new(),
    };
    if run_id.is_empty() {
        return runs
            .iter()
            .find(|r| {
                r.destination_id().as_str() == dest_id && is_adoption(r) && is_active(r.status())
            })
            .map_or_else(
                || AdoptProgress {
                    waiting: false,
                    ..waiting("")
                },
                |r| waiting(r.id().as_str()),
            );
    }
    match runs.iter().find(|r| r.id().as_str() == run_id) {
        None => waiting(run_id),
        Some(run) if is_active(run.status()) => waiting(run_id),
        Some(run) => {
            let ok = run.status() == RunStatus::Ok;
            AdoptProgress {
                run_id: run_id.to_string(),
                waiting: false,
                ended: true,
                ok,
                error_text: if ok {
                    String::new()
                } else if run.status() == RunStatus::Interrupted {
                    run.interruption_reason().map_or_else(
                        || crate::ui_texts::GuiText::Interrupted.text(),
                        |r| crate::i18n::tr(&r.message()),
                    )
                } else if let Some(kind) = run
                    .error_kind()
                    .filter(|k| *k != kestic_i18n::codes::ErrorKind::Unknown)
                {
                    crate::i18n::tr(
                        &kind.message(run.exit_code(), run.status() == RunStatus::Warning),
                    )
                } else {
                    run.summary_message()
                        .map(str::to_owned)
                        .filter(|m| !m.is_empty())
                        .unwrap_or_else(|| run_status(run).0)
                },
            }
        }
    }
}

/// What the step «Summary» of a connected repository shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SummaryView {
    /// «Repository ID: 1a2b3c4d»; «Repository ID unknown» when none is recorded.
    repository_text: String,
    /// «6 snapshots»; empty when the snapshots could not be listed.
    snapshots_text: String,
    /// One line per computer with Kestic backups, this computer marked.
    host_lines: Vec<String>,
    /// «2 snapshots without a Kestic tag»; empty when the snapshots could not be listed.
    untagged_text: String,
    /// «Maintenance: Manual only» when the saved destination prunes and checks only by hand.
    maintenance_text: String,
    /// Why the snapshots could not be listed; empty when they were.
    pub(crate) error_text: String,
    /// True when the destination holds at least one Kestic backup of another computer.
    has_other_host_backups: bool,
}

/// The short form of a repository ID, as `restic` prints it.
fn short_repository_id(id: &str) -> &str {
    id.get(..8).unwrap_or(id)
}

fn host_line(hostname: &str, backup_count: u64, this_computer: bool) -> String {
    if hostname.is_empty() {
        return i18np(
            "Unknown computer: %1 Kestic backup",
            "Unknown computer: %1 Kestic backups",
            backup_count,
            &[],
        );
    }
    if this_computer {
        return i18np(
            "‘%2’ (this computer): %1 Kestic backup",
            "‘%2’ (this computer): %1 Kestic backups",
            backup_count,
            &[hostname],
        );
    }
    i18np(
        "‘%2’: %1 Kestic backup",
        "‘%2’: %1 Kestic backups",
        backup_count,
        &[hostname],
    )
}

/// «Maintenance: Manual only» when `maintenance` neither prunes nor checks on a schedule.
fn manual_maintenance_text(maintenance: Option<&MaintenanceSchedule>) -> String {
    let manual = maintenance.is_some_and(|m| {
        m.prune == MaintenanceEntrySchedule::ManualOnly
            && m.check == MaintenanceEntrySchedule::ManualOnly
    });
    if manual {
        i18n("Maintenance: Manual only").to_string()
    } else {
        String::new()
    }
}

/// The step «Summary» for `dto`; `error_text` says why the snapshots could not be listed, and
/// `maintenance` is the maintenance of the saved destination.
pub(crate) fn summary_view(
    dto: Option<&RepositorySummaryDto>,
    maintenance: Option<&MaintenanceSchedule>,
    error_text: String,
) -> SummaryView {
    let repository_text = match dto.and_then(|d| d.repository_id.as_deref()) {
        Some(id) if !id.is_empty() => i18n("Repository ID: %1").subs(&[short_repository_id(id)]),
        _ => i18n("Repository ID unknown").to_string(),
    };
    let listed = dto.filter(|_| error_text.is_empty());
    let (snapshots_text, host_lines, untagged_text) = match listed {
        None => (String::new(), Vec::new(), String::new()),
        Some(d) => {
            let mut lines: Vec<String> = d
                .hosts
                .iter()
                .map(|h| host_line(&h.hostname, h.backup_count, h.this_computer))
                .collect();
            if lines.is_empty() {
                lines.push(i18n("No Kestic backups").to_string());
            }
            (
                snapshot_count_text(d.snapshot_count),
                lines,
                i18np(
                    "%1 snapshot without a Kestic tag",
                    "%1 snapshots without a Kestic tag",
                    d.untagged_count,
                    &[],
                ),
            )
        }
    };
    SummaryView {
        repository_text,
        snapshots_text,
        host_lines,
        untagged_text,
        maintenance_text: manual_maintenance_text(maintenance),
        error_text,
        has_other_host_backups: listed.is_some_and(|d| {
            d.hosts
                .iter()
                .any(|h| !h.this_computer && h.backup_count > 0)
        }),
    }
}

/// What [`first_with_found_backups`] found: the destination, and whether every destination it
/// asked answered, so that a lookup without a find can be asked again later.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FoundBackups {
    pub(crate) destination_id: Option<String>,
    pub(crate) complete: bool,
}

/// The first of `destination_ids`, in their order, whose repository holds a Kestic backup this
/// computer has not set up; `listed` asks the daemon for one destination. A destination that
/// cannot be read counts as one without backups but makes the answer incomplete, and the
/// destinations after the first find are not asked.
pub(crate) fn first_with_found_backups<E>(
    destination_ids: &[String],
    mut listed: impl FnMut(&str) -> Result<AdoptableBackupsDto, E>,
) -> FoundBackups {
    let mut complete = true;
    let destination_id = destination_ids
        .iter()
        .find(|id| match listed(id) {
            Ok(dto) if dto.error_kind.is_none() => !dto.backups.is_empty(),
            _ => {
                complete = false;
                false
            }
        })
        .cloned();
    FoundBackups {
        destination_id,
        complete,
    }
}

/// The heading of the overview of an instance without backups whose destination `name` holds
/// backups of other computers.
pub(crate) fn found_backups_heading(name: &str) -> String {
    i18n("Backups found on ‘%1’").subs(&[name])
}

#[cfg(test)]
mod tests;
