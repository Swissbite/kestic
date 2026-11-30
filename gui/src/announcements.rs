// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! What a screen reader announces when a backup run starts, ends or fails: each new state is
//! compared with the one before it.

use crate::i18n::i18n;
use crate::status_texts::{format_run_status, localized_last_error};
use kestic_core::model::{Run, RunId, RunKind, RunStatus};
use kestic_daemon::dbus_api::BackupSummaryDto;
use std::collections::HashMap;

/// One text for the screen reader; `assertive` interrupts what it reads, else it waits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Announcement {
    pub message: String,
    pub assertive: bool,
}

/// The runs of one backup as the previous state had them.
#[derive(Default)]
struct SeenRuns {
    started: Option<RunId>,
    ended: Option<RunId>,
}

/// Remembers the runs of each backup between two states.
#[derive(Default)]
pub struct RunAnnouncer {
    seen: Option<HashMap<String, SeenRuns>>,
}

fn backup_run(run: Option<&Run>) -> Option<&Run> {
    run.filter(|r| matches!(r.kind, RunKind::Backup { .. }))
}

fn has_ended(run: &Run) -> bool {
    !matches!(run.status, RunStatus::Running | RunStatus::Pending)
}

fn started(name: &str) -> Announcement {
    Announcement {
        message: i18n("%1: Backup started").subs(&[name]),
        assertive: false,
    }
}

fn ended(summary: &BackupSummaryDto, run: &Run) -> Announcement {
    let name = summary.backup.name.as_str();
    if run.status == RunStatus::Error {
        return Announcement {
            message: i18n("%1: Backup failed: %2").subs(&[name, &localized_last_error(summary)]),
            assertive: true,
        };
    }
    let status = format_run_status(&run.kind, run.status).0;
    let cause = if run.status == RunStatus::Warning {
        localized_last_error(summary)
    } else {
        String::new()
    };
    let outcome = if cause.is_empty() {
        status
    } else {
        format!("{status} · {cause}")
    };
    Announcement {
        message: i18n("%1: Backup finished: %2").subs(&[name, &outcome]),
        assertive: false,
    }
}

/// A start of «Back Up Now» that the daemon refused, with its reason.
pub fn refused_start(name: &str, reason: &str) -> Announcement {
    Announcement {
        message: i18n("%1: Backup could not be started: %2").subs(&[name, reason]),
        assertive: true,
    }
}

impl RunAnnouncer {
    /// The announcements from the previous state to `backups`. The first state is only
    /// remembered: what ran before the window opened is not news.
    pub fn observe(&mut self, backups: &[BackupSummaryDto]) -> Vec<Announcement> {
        let previous = self.seen.take();
        let mut out = Vec::new();
        let mut now = HashMap::new();
        for summary in backups {
            let active = backup_run(summary.active_run.as_ref())
                .filter(|r| r.status == RunStatus::Running)
                .map(|r| r.id.clone());
            let last = backup_run(summary.last_run.as_ref()).filter(|r| has_ended(r));
            let before = previous
                .as_ref()
                .and_then(|p| p.get(summary.backup.id.as_str()));
            let mut seen = SeenRuns {
                started: before.and_then(|b| b.started.clone()),
                ended: last.map(|r| r.id.clone()),
            };
            if let Some(before) = before {
                let new_end = last.filter(|r| before.ended.as_ref() != Some(&r.id));
                if let Some(id) = &active {
                    if before.started.as_ref() != Some(id) {
                        out.push(started(&summary.backup.name));
                        seen.started = Some(id.clone());
                    }
                }
                if let Some(run) = new_end {
                    let ran = matches!(
                        run.status,
                        RunStatus::Ok | RunStatus::Warning | RunStatus::Error
                    );
                    // A run that started and ended between two states was not announced yet.
                    if ran && before.started.as_ref() != Some(&run.id) && active.is_none() {
                        out.push(started(&summary.backup.name));
                    }
                    out.push(ended(summary, run));
                }
            } else {
                seen.started = active.or_else(|| last.map(|r| r.id.clone()));
            }
            now.insert(summary.backup.id.as_str().to_string(), seen);
        }
        self.seen = Some(now);
        out
    }
}

#[cfg(test)]
#[path = "announcements_tests.rs"]
mod tests;
