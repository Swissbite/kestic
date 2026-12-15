// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Schedule/condition/maintenance editing, pause/resume controls, settings, run details,
//! clipboard, and quit confirmation for [`super::qobject::KesticApp`].

use super::daemon_call::Lane;
use super::{Finish, qobject};
use crate::backup::dto_builders::{
    build_provider, clone_updated_backup_conditions, clone_updated_backup_schedule, json_or,
};
use crate::backup::summary_texts::{
    format_duration_ms, format_maintenance_summary, preview_next_schedule_slots,
};
use crate::i18n::{daemon_unavailable_text, i18n};
use crate::qt_bridge;
use crate::run::run_log_texts;
use crate::run::run_texts::{
    self, run_detail_subtitle, run_detail_title, run_result_summary, run_status,
};
use crate::state_cache::{cached_destination_kind, shared_state};
use crate::time_texts::{cached_daemon_now, cached_today_iso_date};
use cxx_qt::CxxQtType;
use cxx_qt_lib::QString;
use kestic_core::model::{
    BackupId, EVERY_N_DAYS_RANGE, EVERY_N_HOURS_RANGE, MaintenanceSchedule, NotificationSettings,
    RunConditions, Schedule,
};
use kestic_core::schedule::form::{ScheduleDraft, ScheduleDraftError};
use kestic_core::schedule::scheduler::PauseDuration;
use kestic_core::sync::LockUnpoisoned;
use kestic_i18n::messages::Label;
use std::env;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};

/// How many run details the window has asked for; a detail answers the latest one only.
static RUN_DETAIL_ASKED: AtomicU64 = AtomicU64::new(0);

/// Name of a configured backup from the cached daemon state.
fn cached_backup_name(id: &BackupId) -> Option<String> {
    let guard = shared_state().lock_unpoisoned();
    guard
        .state
        .as_ref()?
        .backups
        .iter()
        .find(|b| &b.backup.id == id)
        .map(|b| b.backup.name.clone())
}

fn parse_pause_duration(kind: &str) -> PauseDuration {
    match kind {
        "1h" => PauseDuration::Hours { hours: 1 },
        "3h" => PauseDuration::Hours { hours: 3 },
        "tomorrow" => PauseDuration::UntilTomorrow,
        _ => PauseDuration::Indefinite,
    }
}

impl qobject::KesticApp {
    pub(super) fn run_destination_maintenance(self: Pin<&mut Self>, destination_id: &QString) {
        let dest_id = destination_id.to_string();
        self.call_daemon(
            Lane::slow(&format!("maintenance:{dest_id}")),
            move |client| client.run_destination_maintenance(&dest_id),
            |app, result| {
                app.finish_daemon_action(result, Finish::Plain);
            },
        );
    }

    pub(super) fn update_destination_maintenance(
        mut self: Pin<&mut Self>,
        dest_id: &QString,
        maintenance_json: &QString,
    ) -> i32 {
        let Some(maint) = self
            .as_mut()
            .parse_json_or_err::<MaintenanceSchedule>(maintenance_json)
        else {
            return 0;
        };
        if self.as_mut().ok_or_show(maint.validate()).is_none() {
            return 0;
        }
        let dest_id = dest_id.to_string();
        self.request_daemon(
            Lane::settings(),
            move |client| client.update_destination_maintenance(&dest_id, &maint),
            |app, result| {
                (
                    app.finish_daemon_action(result, Finish::Plain).is_some(),
                    String::new(),
                )
            },
        )
    }

    pub(super) fn update_destination_untagged_retention(
        mut self: Pin<&mut Self>,
        dest_id: &QString,
        config_json: &QString,
    ) -> i32 {
        let Some(cfg) = self
            .as_mut()
            .parse_json_or_err::<kestic_core::model::UntaggedRetentionConfig>(config_json)
        else {
            return 0;
        };
        if self.as_mut().ok_or_show(cfg.validate()).is_none() {
            return 0;
        }
        let dest_id = dest_id.to_string();
        self.request_daemon(
            Lane::settings(),
            move |client| client.update_destination_untagged_retention(&dest_id, &cfg),
            |app, result| {
                (
                    app.finish_daemon_action(result, Finish::Plain).is_some(),
                    String::new(),
                )
            },
        )
    }

    pub(super) fn update_backup_schedule(
        mut self: Pin<&mut Self>,
        backup_id: &QString,
        schedule_json: &QString,
        overdue_threshold: i32,
        revision: &QString,
    ) -> i32 {
        let Some(existing) = self.as_mut().existing_backup_or_err(&backup_id.to_string()) else {
            return 0;
        };
        let Some(schedule) = self.as_mut().parse_json_or_err::<Schedule>(schedule_json) else {
            return 0;
        };
        let threshold_opt = u32::try_from(overdue_threshold).ok().filter(|&t| t > 0);
        self.save_backup_edit(existing.id, revision.to_string(), move |backup, _| {
            clone_updated_backup_schedule(backup, schedule, threshold_opt)
        })
    }

    pub(super) fn update_backup_conditions(
        mut self: Pin<&mut Self>,
        backup_id: &QString,
        conditions_json: &QString,
        revision: &QString,
    ) -> i32 {
        let Some(existing) = self.as_mut().existing_backup_or_err(&backup_id.to_string()) else {
            return 0;
        };
        let Some(conditions) = self
            .as_mut()
            .parse_json_or_err::<RunConditions>(conditions_json)
        else {
            return 0;
        };
        self.save_backup_edit(existing.id, revision.to_string(), move |backup, _| {
            // The destination as it is now: an earlier reassign on the same lane is in effect.
            let dest_kind = cached_destination_kind(backup.destination_id.as_str());
            clone_updated_backup_conditions(backup, conditions, dest_kind.as_ref())
        })
    }

    pub(super) fn update_settings(
        self: Pin<&mut Self>,
        default_overdue_threshold: i32,
        manual_only_hint_days: i32,
        on_error: bool,
        on_warning: bool,
        on_overdue: bool,
        on_maintenance_failed: bool,
    ) -> i32 {
        let threshold = u32::try_from(default_overdue_threshold).unwrap_or(0).max(1);
        let hint_days = u32::try_from(manual_only_hint_days).unwrap_or(0).max(1);
        let notifications = NotificationSettings {
            on_error,
            on_warning,
            on_overdue,
            on_maintenance_failed,
            // No control in the settings changes it, so it keeps its stored value.
            on_restic_update: *self.notif_on_restic_update(),
        };
        self.request_daemon(
            Lane::settings(),
            move |client| client.update_settings(threshold, hint_days, &notifications),
            |app, result| {
                (
                    app.finish_daemon_action(result, Finish::Plain).is_some(),
                    String::new(),
                )
            },
        )
    }

    /// Sets the source of restic; the request succeeds once the daemon took it.
    pub(super) fn set_restic_provider(
        mut self: Pin<&mut Self>,
        kind: &QString,
        custom_path: &QString,
    ) -> i32 {
        // A source chosen now wins over a switch that waits for a download.
        self.as_mut()
            .rust_mut()
            .restic_switch_after_install
            .cancel();
        self.as_mut().set_restic_action_error(QString::from(""));
        let Some(provider) = self
            .as_mut()
            .ok_or_show(build_provider(&kind.to_string(), &custom_path.to_string()))
        else {
            return 0;
        };
        self.request_daemon(
            Lane::slow("restic-source"),
            move |client| client.set_restic_provider(&provider),
            |app, result| {
                (
                    app.finish_daemon_action(result, Finish::Plain).is_some(),
                    String::new(),
                )
            },
        )
    }

    pub(super) fn update_expert_mode(self: Pin<&mut Self>, enabled: bool) -> i32 {
        self.request_daemon(
            Lane::settings(),
            move |client| client.set_expert_mode(enabled),
            |app, result| {
                (
                    app.finish_daemon_action(result, Finish::Plain).is_some(),
                    String::new(),
                )
            },
        )
    }

    pub(super) fn pause_global(self: Pin<&mut Self>, duration_kind: &QString) {
        let duration = parse_pause_duration(&duration_kind.to_string());
        self.call_daemon(
            Lane::all_backups(),
            move |client| client.pause_global(&duration),
            |app, result| {
                app.finish_daemon_action(result, Finish::NotifyOnError);
            },
        );
    }

    pub(super) fn resume_global(self: Pin<&mut Self>) {
        self.call_daemon(
            Lane::all_backups(),
            |client| client.resume_global(),
            |app, result| {
                app.finish_daemon_action(result, Finish::NotifyOnError);
            },
        );
    }

    pub(super) fn pause_backup(self: Pin<&mut Self>, backup_id: &QString, duration_kind: &QString) {
        let b_id = backup_id.to_string();
        let duration = parse_pause_duration(&duration_kind.to_string());
        self.call_daemon(
            Lane::backup(&b_id),
            move |client| client.pause_backup(&b_id, &duration),
            |app, result| {
                app.finish_daemon_action(result, Finish::NotifyOnError);
            },
        );
    }

    pub(super) fn resume_backup(self: Pin<&mut Self>, backup_id: &QString) {
        let b_id = backup_id.to_string();
        self.call_daemon(
            Lane::backup(&b_id),
            move |client| client.resume_backup(&b_id),
            |app, result| {
                app.finish_daemon_action(result, Finish::NotifyOnError);
            },
        );
    }

    /// Returns the status icon name for `run_id` from the cached daemon state, or empty if
    /// unavailable.
    pub(super) fn run_status_icon(&self, run_id: &QString) -> QString {
        let run_id = run_id.to_string();
        let guard = shared_state().lock_unpoisoned();
        let Some(state) = &guard.state else {
            return QString::default();
        };
        state
            .recent_runs
            .iter()
            .find(|r| r.id().as_str() == run_id)
            .map_or_else(QString::default, |r| QString::from(run_status(r).1))
    }

    /// Loads the detail of the run `run_id`; the request's result says whether it arrived (the
    /// `selected_run_*` properties then hold it).
    pub(super) fn load_run_detail(mut self: Pin<&mut Self>, run_id: &QString) -> i32 {
        if self.selected_run_id() != run_id {
            self.as_mut().clear_run_detail(run_id);
        }
        let run_id = run_id.to_string();
        let asked = RUN_DETAIL_ASKED.fetch_add(1, Ordering::SeqCst) + 1;
        self.request_daemon_with(
            // A stale reply is dropped (below), so the requests need no order of their own.
            Lane::Alone,
            move |client| client.get_run_detail(&run_id),
            |_| false,
            move |mut app, result| {
                // Only the detail asked for last is shown, whichever run the earlier ones were for.
                if RUN_DETAIL_ASKED.load(Ordering::SeqCst) != asked {
                    return (false, String::new());
                }
                let detail = match result {
                    Ok(reply) => app.as_mut().ok_or_show_dbus(reply),
                    Err(_) => {
                        app.as_mut().show_action_error(&daemon_unavailable_text());
                        None
                    }
                };
                let Some(detail) = detail else {
                    return (false, String::new());
                };
                app.as_mut().apply_run_detail(detail);
                (true, String::new())
            },
        )
    }

    /// Shows no run while the detail of `run_id` is on its way, never the previous run's.
    fn clear_run_detail(mut self: Pin<&mut Self>, run_id: &QString) {
        let empty = QString::from("");
        self.as_mut().set_selected_run_id(run_id.clone());
        self.as_mut().set_selected_run_title(empty.clone());
        self.as_mut().set_selected_run_status_line(empty.clone());
        self.as_mut().set_selected_run_subtitle(empty.clone());
        self.as_mut().set_selected_run_status_icon(empty.clone());
        self.as_mut().set_selected_run_status_color(empty.clone());
        self.as_mut().set_selected_run_result_summary(empty.clone());
        self.as_mut().set_selected_run_error_summary(empty.clone());
        self.as_mut().set_selected_run_error_kind(empty.clone());
        self.as_mut().set_selected_run_error_action(empty.clone());
        self.as_mut().set_selected_run_error_raw(empty.clone());
        self.as_mut()
            .set_selected_run_unreadable_json(QString::from("[]"));
        self.as_mut()
            .set_selected_run_clean_up_json(QString::from("[]"));
        self.as_mut()
            .set_selected_run_commands_json(QString::from("[]"));
        self.as_mut()
            .set_selected_run_transparent_command(empty.clone());
        self.as_mut().set_selected_run_log_path(empty.clone());
        self.as_mut().set_selected_run_backup_id(empty);
    }

    fn apply_run_detail(mut self: Pin<&mut Self>, detail: kestic_daemon::dbus_api::RunDetailDto) {
        #[derive(serde::Serialize)]
        struct CmdDisplay {
            command: String,
            meta: String,
        }

        let title = run_detail_title(&detail.run);
        let (status_text, status_icon, status_color) = run_status(&detail.run);
        let dur = detail
            .run
            .duration_ms()
            .map_or_else(|| String::from("–"), format_duration_ms);
        let status_line = format!("{status_text} · {dur}");
        let subtitle = run_detail_subtitle(
            &detail.run,
            detail.backup_name.as_deref(),
            &detail.destination_name,
        );
        let lookup_backup_name = |bid: &kestic_core::model::BackupId| {
            if detail.run.backup_id() == Some(bid) {
                return detail.backup_name.clone();
            }
            cached_backup_name(bid)
        };
        let result_summary =
            run_result_summary(&detail.run, &lookup_backup_name, &detail.destination_name);
        let cmds: Vec<CmdDisplay> = detail
            .transparent_commands
            .iter()
            .enumerate()
            .map(|(idx, cmd)| {
                let meta = detail
                    .run
                    .commands()
                    .get(idx)
                    .map_or_default(run_texts::command_meta);
                CmdDisplay {
                    command: cmd.clone(),
                    meta,
                }
            })
            .collect();
        let transparent_joined = detail.transparent_commands.join("\n");
        let commands_json = json_or(&cmds, "[]");
        let unreadable_json = json_or(&detail.unreadable_files, "[]");
        let clean_up_rows = match detail.run.kind() {
            kestic_core::model::RunKind::Maintenance => {
                run_log_texts::prune_rows(&detail.log_lines)
            }
            _ => Vec::new(),
        };
        let clean_up_json = json_or(&clean_up_rows, "[]");
        let log_path_str = detail
            .run
            .log_path()
            .map_or_default(|p| p.to_string_lossy().into_owned());
        let run_backup_id = detail
            .run
            .backup_id()
            .map_or_default(|b| b.as_str().to_string());

        self.as_mut()
            .set_selected_run_id(QString::from(detail.run.id().as_str()));
        self.as_mut().set_selected_run_title(QString::from(&title));
        self.as_mut()
            .set_selected_run_status_line(QString::from(&status_line));
        self.as_mut()
            .set_selected_run_subtitle(QString::from(&subtitle));
        self.as_mut()
            .set_selected_run_status_icon(QString::from(status_icon));
        self.as_mut()
            .set_selected_run_status_color(QString::from(status_color));
        self.as_mut()
            .set_selected_run_result_summary(QString::from(&result_summary));
        let error_summary = detail.error_kind.map_or_default(|kind| {
            if kind == kestic_i18n::codes::ErrorKind::IncompleteSnapshot
                && !detail.unreadable_files.is_empty()
            {
                return crate::status_texts::unreadable_files_text(detail.unreadable_files.len());
            }
            crate::i18n::tr(&kind.message(
                detail.error_exit_code,
                detail.run.status() == kestic_core::model::RunStatus::Warning,
            ))
        });
        self.as_mut()
            .set_selected_run_error_summary(QString::from(&error_summary));
        self.as_mut().set_selected_run_error_kind(QString::from(
            detail.error_kind.map_or("", |k| k.as_str()),
        ));
        self.as_mut().set_selected_run_error_action(QString::from(
            detail.error_action.map_or("", |a| a.as_str()),
        ));
        self.as_mut().set_selected_run_error_raw(QString::from(
            detail.error_raw_detail.as_deref().unwrap_or(""),
        ));
        self.as_mut()
            .set_selected_run_unreadable_json(QString::from(&unreadable_json));
        self.as_mut()
            .set_selected_run_clean_up_json(QString::from(&clean_up_json));
        self.as_mut()
            .set_selected_run_commands_json(QString::from(&commands_json));
        self.as_mut()
            .set_selected_run_transparent_command(QString::from(&transparent_joined));
        self.as_mut()
            .set_selected_run_log_path(QString::from(&log_path_str));
        self.as_mut()
            .set_selected_run_backup_id(QString::from(&run_backup_id));

        {
            let mut guard = shared_state().lock_unpoisoned();
            guard.run_detail = Some(detail);
        }
        self.as_mut().models_updated();
    }

    pub(super) fn copy_to_clipboard(&self, text: &QString) {
        qt_bridge::ffi::copy_to_clipboard(&text.to_string());
    }

    /// Confirms quitting Kestic. The dialog quits at once: the call is sent on a thread of its
    /// own, and the process waits for pending calls before it ends.
    pub(super) fn confirm_quit(self: Pin<&mut Self>) -> i32 {
        self.request_daemon(
            Lane::Alone,
            |client| client.confirm_quit(),
            |mut app, result| match result {
                Ok(reply) => (app.as_mut().ok_or_show_dbus(reply).is_some(), String::new()),
                Err(_) => {
                    app.as_mut().show_action_error(&daemon_unavailable_text());
                    (false, String::new())
                }
            },
        )
    }

    pub(super) fn home_dir(&self) -> QString {
        let home = env::var("HOME").unwrap_or_else(|_| "/home".to_string());
        QString::from(&home)
    }

    pub(super) fn shorten_home_path(&self, path: &QString) -> QString {
        let home = env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from);
        let shortened = kestic_core::mount::shorten_home_with(&path.to_string(), home.as_deref());
        QString::from(&shortened)
    }

    pub(super) fn recovery_action_label(&self, action_code: &QString) -> QString {
        let label = match kestic_core::restic::RecoveryAction::parse(&action_code.to_string()) {
            Some(action) => crate::i18n::tr(&action.label_message()),
            None => crate::i18n::tr(&Label::Retry.message()),
        };
        QString::from(&label)
    }

    /// The networks known to the system, as a JSON list in the request's result (empty when the
    /// daemon cannot list them).
    pub(super) fn list_known_networks_json(self: Pin<&mut Self>) -> i32 {
        self.request_daemon_with(
            Lane::slow("known-networks"),
            |client| client.list_known_networks(),
            |_| false,
            |_, listed| match listed {
                Ok(Ok(list)) => (true, json_or(&list, "[]")),
                _ => (true, "[]".to_string()),
            },
        )
    }

    pub(super) fn today_iso_date(&self) -> QString {
        QString::from(&cached_today_iso_date())
    }

    pub(super) fn validate_schedule_json(&self, schedule_json: &QString) -> QString {
        QString::from(&validate_schedule_json_reply(&schedule_json.to_string()).to_string())
    }

    pub(super) fn preview_schedule_slots_json(&self, schedule_json: &QString) -> QString {
        let Ok(schedule) = serde_json::from_str::<Schedule>(&schedule_json.to_string()) else {
            return QString::from("[]");
        };
        if schedule.validate().is_err() {
            return QString::from("[]");
        }
        let slots = preview_next_schedule_slots(&schedule, cached_daemon_now());
        QString::from(&json_or(&slots, "[]"))
    }

    pub(super) fn format_maintenance_summary_json(&self, maintenance_json: &QString) -> QString {
        let Ok(maint) = serde_json::from_str::<MaintenanceSchedule>(&maintenance_json.to_string())
        else {
            return QString::from("");
        };
        QString::from(&format_maintenance_summary(&maint))
    }
}

fn validate_schedule_json_reply(schedule_json: &str) -> serde_json::Value {
    let parsed = serde_json::from_str::<ScheduleDraft>(schedule_json);
    let (field, message) = match parsed {
        Ok(draft) => match draft.validate_into_schedule() {
            Ok(_) => ("", String::new()),
            Err(ScheduleDraftError::EmptyWeekdays) => {
                ("weekdays", i18n("Select at least one weekday.").to_string())
            }
            Err(ScheduleDraftError::IntervalDaysOutOfRange) => (
                "interval",
                i18n("Interval must be between %1 and %2 days.").subs(&[
                    &EVERY_N_DAYS_RANGE.start().to_string(),
                    &EVERY_N_DAYS_RANGE.end().to_string(),
                ]),
            ),
            Err(ScheduleDraftError::InvalidStartDate) => (
                "start_date",
                i18n("Enter a valid start date in YYYY-MM-DD format.").to_string(),
            ),
            Err(ScheduleDraftError::IntervalHoursOutOfRange) => (
                "interval",
                i18n("Interval must be between %1 and %2 hours.").subs(&[
                    &EVERY_N_HOURS_RANGE.start().to_string(),
                    &EVERY_N_HOURS_RANGE.end().to_string(),
                ]),
            ),
            Err(ScheduleDraftError::InvalidTime) => ("", i18n("Invalid schedule.").to_string()),
        },
        Err(_) => ("", i18n("Invalid schedule.").to_string()),
    };
    serde_json::json!({
        "field": field,
        "message": message,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// AC-M7-528-2 (c): `validate_schedule_json` keeps reporting field `"start_date"` for invalid
    /// `EveryNDays` draft dates while accepting valid `YYYY-MM-DD` dates.
    #[test]
    fn ac_m7_528_2_c_validate_schedule_json_reports_start_date_field() {
        for bad_date in ["soon", ""] {
            let json = serde_json::json!({
                "kind": "every_n_days",
                "interval_days": 3,
                "start_date": bad_date,
                "hour": 12,
                "minute": 0,
            })
            .to_string();
            let reply = validate_schedule_json_reply(&json);
            assert_eq!(
                reply["field"], "start_date",
                "invalid start_date {bad_date:?} must target start_date field"
            );
            assert!(
                !reply["message"].as_str().unwrap_or_default().is_empty(),
                "invalid start_date {bad_date:?} must provide an error message"
            );
        }

        let valid = serde_json::json!({
            "kind": "every_n_days",
            "interval_days": 3,
            "start_date": "2026-12-09",
            "hour": 12,
            "minute": 0,
        })
        .to_string();
        let ok_reply = validate_schedule_json_reply(&valid);
        assert_eq!(ok_reply["field"], "");
        assert_eq!(ok_reply["message"], "");
    }
}
