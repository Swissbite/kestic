// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! CXX-Qt `RunsModel` implementation (`QAbstractListModel` for recent backup/maintenance runs).

use crate::backup::summary_texts::format_duration_ms;
use crate::models::qobject;
use crate::run::run_texts::run_status;
use crate::shared::rows::{id_at, row_of};
use crate::state_cache::shared_state;
use crate::status_texts::format_run_kind_name;
use crate::time_texts::{daemon_now, format_day_group, format_time_short};
use cxx_qt::CxxQtType;
use cxx_qt_lib::{QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant};
use kestic_core::model::{Run, RunKind, RunStatus};
use kestic_core::sync::LockUnpoisoned;
use kestic_i18n::codes::ErrorKind;
use std::pin::Pin;

model_row!(RunRow {
    run_id: String => "runId",
    title: String => "title",
    status_text: String => "statusText",
    status_icon: String => "statusIcon",
    status_color_kind: String => "statusColorKind",
    day_group: String => "dayGroup",
    time_short: String => "timeShort",
    duration_text: String => "durationText",
    summary_text: String => "summaryText",
});

#[derive(Default)]
pub struct RunsModelRust {
    rows: Vec<RunRow>,
    filter_backup_id: String,
    issues_only: bool,
    query: String,
}

impl RunsModelRust {
    fn compute_rows(&self) -> Vec<RunRow> {
        let guard = shared_state().lock_unpoisoned();
        let Some(state) = &guard.state else {
            return Vec::new();
        };
        let now = daemon_now(state);

        let query_lower = self.query.trim().to_lowercase();
        let mut out = Vec::new();
        for run in &state.recent_runs {
            let backup_id_opt = run.backup_id();
            let backup_id_str = backup_id_opt.map_or_default(|id| id.as_str().to_string());

            if !self.filter_backup_id.is_empty() && backup_id_str != self.filter_backup_id {
                continue;
            }
            if self.issues_only
                && !matches!(
                    run.status(),
                    RunStatus::Error | RunStatus::Warning | RunStatus::Interrupted
                )
            {
                continue;
            }

            let backup_name = backup_id_opt.and_then(|bid| {
                state
                    .backups
                    .iter()
                    .find(|b| &b.backup.id == bid)
                    .map(|b| b.backup.name.as_str())
            });
            let dest_name = state
                .destinations
                .iter()
                .find(|d| &d.destination.id == run.destination_id())
                .map_or_else(
                    || {
                        std::borrow::Cow::Owned(crate::i18n::tr(
                            &kestic_i18n::messages::deleted_destination_message(),
                        ))
                    },
                    |d| std::borrow::Cow::Borrowed(d.destination.name.as_str()),
                );
            let dest_name = dest_name.as_ref();

            let title = format_run_kind_name(run, backup_name, dest_name);
            let summary_text = run_summary_text(run);

            if !query_lower.is_empty()
                && !title.to_lowercase().contains(&query_lower)
                && !dest_name.to_lowercase().contains(&query_lower)
                && !backup_name.is_some_and(|n| n.to_lowercase().contains(&query_lower))
                && !summary_text.to_lowercase().contains(&query_lower)
            {
                continue;
            }

            let (status_text, status_icon, status_color_kind) = run_status(run);
            let duration_text = run
                .duration_ms()
                .map_or_else(|| status_text.clone(), format_duration_ms);
            out.push(RunRow {
                run_id: run.id().as_str().to_string(),
                title,
                status_text,
                status_icon: status_icon.to_string(),
                status_color_kind: status_color_kind.to_string(),
                day_group: format_day_group(run.started_at(), now),
                time_short: format_time_short(run.started_at()),
                duration_text,
                summary_text,
            });
        }
        out
    }
}

/// Localized summary line for a run in the history list.
fn run_summary_text(run: &Run) -> String {
    match run.status() {
        RunStatus::Ok => {
            if matches!(run.kind(), RunKind::Restore { .. })
                && run
                    .restore()
                    .is_some_and(|r| r.files_new + r.files_overwritten == 0)
            {
                crate::i18n::tr(&kestic_i18n::messages::nothing_restored_message())
            } else {
                String::new()
            }
        }
        RunStatus::Cancelled | RunStatus::Interrupted | RunStatus::Running | RunStatus::Pending => {
            String::new()
        }
        RunStatus::Error | RunStatus::Warning => {
            if matches!(run.kind(), RunKind::Restore { .. })
                && run.status() == RunStatus::Warning
                && run.error_kind().is_none_or(|k| k == ErrorKind::Unknown)
                && run
                    .restore()
                    .is_some_and(|r| r.files_new + r.files_overwritten == 0)
            {
                return crate::i18n::tr(&kestic_i18n::messages::nothing_restored_message());
            }
            let is_warning = run.status() == RunStatus::Warning;
            let kind = run.error_kind().unwrap_or(ErrorKind::Unknown);
            let base = crate::i18n::tr(&kind.message(run.exit_code(), is_warning));
            if kind == ErrorKind::Unknown
                && let Some(raw) = run
                    .summary_message()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            {
                let base_head = base.strip_suffix('.').unwrap_or(&base);
                format!("{base_head}: {raw}")
            } else {
                base
            }
        }
    }
}

list_model!(
    RunsModel,
    RunRow,
    same: |a, b| a.run_id == b.run_id && a.day_group == b.day_group,
    begin_reset: begin_reset_runs,
    end_reset: end_reset_runs,
    index: index_runs,
    changed: data_changed_runs,
);

impl qobject::RunsModel {
    /// Row of the run `run_id`, or -1 if unknown.
    pub(crate) fn row_of(&self, run_id: &QString) -> i32 {
        let run_id = run_id.to_string();
        row_of(&self.rows, |row| row.run_id == run_id)
    }

    /// Id of the run in `row`, empty if there is no such row.
    pub(crate) fn id_at(&self, row: i32) -> QString {
        id_at(&self.rows, row, |row| &row.run_id)
    }

    pub(crate) fn set_filter(
        mut self: Pin<&mut Self>,
        backup_id: &QString,
        issues_only: bool,
        query: &QString,
    ) {
        {
            let mut rust = self.as_mut().rust_mut();
            rust.filter_backup_id = backup_id.to_string();
            rust.issues_only = issues_only;
            rust.query = query.to_string();
        }
        self.sync();
    }
}

#[cfg(test)]
mod tests {
    use super::run_summary_text;
    use kestic_core::clock::FakeClock;
    use kestic_core::model::{
        Backup, Destination, DestinationKind, RestoreStats, Run, RunKind, Source,
    };
    use kestic_i18n::codes::ErrorKind;
    use time::macros::datetime;

    fn sample_backup() -> Backup {
        let dest = Destination::new(
            "NAS",
            DestinationKind::Local {
                path: "/srv/nas".into(),
            },
        )
        .expect("dest");
        Backup::new("Docs", Source::folder("/home/u/docs"), dest.id).expect("backup")
    }

    fn running_run(kind: RunKind) -> (FakeClock, Run) {
        let clock = FakeClock::new(datetime!(2026-12-01 10:00:00 UTC));
        let backup = sample_backup();
        let dest = backup.destination_id.clone();
        let run = match kind {
            RunKind::Backup { .. } => Run::new_backup(&clock, &backup),
            RunKind::Maintenance => Run::new_maintenance(&clock, dest),
            RunKind::Restore { backup_id } => Run::new_restore(&clock, dest, backup_id),
            RunKind::Meta { backup_id } => Run::new_meta(&clock, dest, backup_id),
        }
        .expect("run");
        (clock, run)
    }

    #[test]
    fn issue_351_ok_cancelled_interrupted_leave_summary_empty_except_empty_restore() {
        let backup = sample_backup();
        let bid = backup.id;
        let (clock, mut ok_backup) = running_run(RunKind::Backup {
            backup_id: bid.clone(),
        });
        ok_backup.finish_ok(&clock, Some(0)).expect("ok");
        ok_backup.set_summary_message(Some("Completed".to_string()));
        assert_eq!(run_summary_text(&ok_backup), "");

        let (clock, mut cancelled) = running_run(RunKind::Backup {
            backup_id: bid.clone(),
        });
        cancelled.finish_cancelled(&clock, None).expect("cancelled");
        cancelled.set_summary_message(Some("Cancelled".to_string()));
        assert_eq!(run_summary_text(&cancelled), "");

        let (clock, mut interrupted) = running_run(RunKind::Backup {
            backup_id: bid.clone(),
        });
        interrupted
            .finish_interrupted(&clock, None, None)
            .expect("interrupted");
        interrupted.set_summary_message(Some("Interrupted by system sleep".to_string()));
        assert_eq!(run_summary_text(&interrupted), "");

        let (clock, mut empty_restore) = running_run(RunKind::Restore {
            backup_id: Some(bid),
        });
        empty_restore
            .set_restore_stats(RestoreStats {
                target_dir: "/tmp/out".to_string(),
                ..RestoreStats::default()
            })
            .expect("restore stats");
        empty_restore.finish_ok(&clock, Some(0)).expect("ok");
        assert_eq!(run_summary_text(&empty_restore), "Nothing restored");
    }

    #[test]
    fn issue_351_error_and_warning_translate_from_error_kind_without_double_punctuation() {
        let backup = sample_backup();
        let bid = backup.id;

        let (clock, mut wrong_pw) = running_run(RunKind::Backup {
            backup_id: bid.clone(),
        });
        wrong_pw
            .finish_error(&clock, Some(1), Some(ErrorKind::WrongPassword))
            .expect("error");
        wrong_pw.set_summary_message(Some(
            "Wrong password: Fatal: wrong password or no key found".to_string(),
        ));
        assert_eq!(run_summary_text(&wrong_pw), "Saved password does not match");

        let (clock, mut incomplete) = running_run(RunKind::Backup {
            backup_id: bid.clone(),
        });
        incomplete
            .finish_warning(&clock, Some(3), Some(ErrorKind::IncompleteSnapshot))
            .expect("warning");
        incomplete.set_summary_message(Some(
            "Backed up – except some files that Kestic could not read.: Warning: at least one source file could not be read"
                .to_string(),
        ));
        assert_eq!(
            run_summary_text(&incomplete),
            "Backed up – except some files that Kestic could not read."
        );

        let (clock, mut unknown) = running_run(RunKind::Backup { backup_id: bid });
        unknown
            .finish_error(&clock, Some(2), Some(ErrorKind::Unknown))
            .expect("error");
        unknown.set_summary_message(Some("Fatal: disk full".to_string()));
        assert_eq!(
            run_summary_text(&unknown),
            "Unknown error (code 2): Fatal: disk full"
        );
    }

    #[test]
    fn snapshot_missing_translates_in_runs_model() {
        let (clock, mut run) = running_run(RunKind::Restore { backup_id: None });
        run.finish_error(&clock, Some(1), Some(ErrorKind::SnapshotMissing))
            .expect("error");
        run.set_summary_message(Some("Fatal: no matching ID found".to_string()));
        assert_eq!(
            run_summary_text(&run),
            "The snapshot no longer exists at the destination"
        );
    }
}
