// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Schedule/condition/maintenance editing, pause/resume controls, settings, run details,
//! clipboard, and quit confirmation for [`super::qobject::KesticApp`].

use super::daemon_call::Lane;
use super::{Finish, qobject};
use crate::backup::dto_builders::{
    build_provider, clone_updated_backup_conditions, clone_updated_backup_schedule,
    clone_updated_backup_schedule_with_reminder, json_or,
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
    ON_CONNECT_MIN_INTERVAL_HOURS_RANGE, Run, RunConditions, Schedule,
};
use kestic_core::schedule::form::{ScheduleDraft, ScheduleDraftError};
use kestic_core::schedule::scheduler::PauseDuration;
use kestic_core::sync::LockUnpoisoned;
use kestic_daemon::dbus_api::{DaemonStateDto, KesticClient};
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
        self.request_daemon_ok(Lane::settings(), Finish::Plain, move |client| {
            client.update_destination_maintenance(&dest_id, &maint)
        })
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
        self.request_daemon_ok(Lane::settings(), Finish::Plain, move |client| {
            client.update_destination_untagged_retention(&dest_id, &cfg)
        })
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

    pub(super) fn update_backup_schedule_with_reminder(
        mut self: Pin<&mut Self>,
        backup_id: &QString,
        schedule_json: &QString,
        overdue_threshold: i32,
        unplugged_reminder_days: i32,
        revision: &QString,
    ) -> i32 {
        let Some(existing) = self.as_mut().existing_backup_or_err(&backup_id.to_string()) else {
            return 0;
        };
        let Some(schedule) = self.as_mut().parse_json_or_err::<Schedule>(schedule_json) else {
            return 0;
        };
        let threshold_opt = u32::try_from(overdue_threshold).ok().filter(|&t| t > 0);
        let reminder_opt = u32::try_from(unplugged_reminder_days)
            .ok()
            .filter(|&d| d > 0);
        self.save_backup_edit(existing.id, revision.to_string(), move |backup, _| {
            clone_updated_backup_schedule_with_reminder(
                backup,
                schedule,
                threshold_opt,
                reminder_opt,
            )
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
            on_restic_update: self.rust().notif_on_restic_update,
        };
        self.request_daemon_ok(Lane::settings(), Finish::Plain, move |client| {
            client.update_settings(threshold, hint_days, &notifications)
        })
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

    pub(super) fn set_recovery_kit_reminder(self: Pin<&mut Self>, interval_months: i32) -> i32 {
        let months = u32::try_from(interval_months).unwrap_or(u32::MAX);
        self.request_daemon(
            Lane::settings(),
            move |client| client.set_recovery_kit_reminder(months),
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
            KesticClient::resume_global,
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

    /// Loads the detail of the run `run_id`; the request's result says whether it arrived (the
    /// `selected_run_*` properties then hold it).
    pub(super) fn load_run_detail(mut self: Pin<&mut Self>, run_id: &QString) -> i32 {
        if self.selected_run_id() != run_id {
            self.as_mut().prepare_run_detail(run_id);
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

    /// Pre-populates header and summary fields from `recent_runs` while `run_id`'s detail is on
    /// its way, clearing only detail-only fields and cached log rows from any previous run.
    fn prepare_run_detail(mut self: Pin<&mut Self>, run_id: &QString) {
        let run_id_str = run_id.to_string();
        let header = {
            let mut guard = shared_state().lock_unpoisoned();
            guard.run_detail = None;
            guard
                .state
                .as_ref()
                .and_then(|s| cached_run_detail_header(s, &run_id_str))
        };
        let fields = header.unwrap_or_default();
        self.as_mut().set_run_detail_header_fields(run_id, &fields);
        self.as_mut().clear_run_detail_only_fields();
    }

    fn set_run_detail_header_fields(
        mut self: Pin<&mut Self>,
        run_id: &QString,
        fields: &RunDetailHeaderFields,
    ) {
        self.as_mut().set_selected_run_id(run_id.clone());
        self.as_mut()
            .set_selected_run_title(QString::from(&fields.title));
        self.as_mut()
            .set_selected_run_status_line(QString::from(&fields.status_line));
        self.as_mut()
            .set_selected_run_subtitle(QString::from(&fields.subtitle));
        self.as_mut()
            .set_selected_run_status_icon(QString::from(fields.status_icon));
        self.as_mut()
            .set_selected_run_status_color(QString::from(fields.status_color));
        self.as_mut()
            .set_selected_run_result_summary(QString::from(&fields.result_summary));
        self.as_mut()
            .set_selected_run_log_path(QString::from(&fields.log_path));
        self.as_mut()
            .set_selected_run_backup_id(QString::from(&fields.backup_id));
        self.as_mut()
            .set_selected_run_destination_id(QString::from(&fields.destination_id));
        self.as_mut()
            .set_selected_run_destination_name(QString::from(&fields.destination_name));
    }

    fn clear_run_detail_only_fields(mut self: Pin<&mut Self>) {
        let empty = QString::from("");
        let empty_list = QString::from("[]");
        self.as_mut().set_selected_run_error_summary(empty.clone());
        self.as_mut().set_selected_run_error_kind(empty.clone());
        self.as_mut().set_selected_run_error_action(empty.clone());
        self.as_mut().set_selected_run_error_raw(empty.clone());
        self.as_mut()
            .set_selected_run_unreadable_json(empty_list.clone());
        self.as_mut()
            .set_selected_run_clean_up_json(empty_list.clone());
        self.as_mut().set_selected_run_commands_json(empty_list);
        self.as_mut().set_selected_run_transparent_command(empty);
    }

    fn apply_run_detail(mut self: Pin<&mut Self>, detail: kestic_daemon::dbus_api::RunDetailDto) {
        #[derive(serde::Serialize)]
        struct CmdDisplay {
            command: String,
            meta: String,
        }

        let lookup_backup_name = |bid: &kestic_core::model::BackupId| {
            if detail.run.backup_id() == Some(bid) {
                return detail.backup_name.clone();
            }
            cached_backup_name(bid)
        };
        let header = build_run_detail_header_fields(
            &detail.run,
            detail.backup_name.as_deref(),
            &detail.destination_name,
            &lookup_backup_name,
        );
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

        let run_id = QString::from(detail.run.id().as_str());
        self.as_mut().set_run_detail_header_fields(&run_id, &header);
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

        {
            let mut guard = shared_state().lock_unpoisoned();
            guard.run_detail = Some(detail);
        }
        self.as_mut().models_updated();
    }

    /// Confirms quitting Kestic. The dialog quits at once: the call is sent on a thread of its
    /// own, and the process waits for pending calls before it ends.
    pub(super) fn confirm_quit(self: Pin<&mut Self>) -> i32 {
        self.request_daemon(
            Lane::Alone,
            KesticClient::confirm_quit,
            |mut app, result| match result {
                Ok(reply) => (app.as_mut().ok_or_show_dbus(reply).is_some(), String::new()),
                Err(_) => {
                    app.as_mut().show_action_error(&daemon_unavailable_text());
                    (false, String::new())
                }
            },
        )
    }

    /// The networks known to the system, as a JSON list in the request's result (empty when the
    /// daemon cannot list them).
    pub(super) fn list_known_networks_json(self: Pin<&mut Self>) -> i32 {
        self.request_daemon_with(
            Lane::slow("known-networks"),
            KesticClient::list_known_networks,
            |_| false,
            |_, listed| match listed {
                Ok(Ok(list)) => (true, json_or(&list, "[]")),
                _ => (true, "[]".to_string()),
            },
        )
    }
}

/// Header and summary fields of the run detail view that can be rendered immediately from
/// `DaemonStateDto::recent_runs` and refreshed verbatim from `RunDetailDto`.
#[derive(Debug, Default, PartialEq, Eq)]
struct RunDetailHeaderFields {
    title: String,
    status_line: String,
    subtitle: String,
    status_icon: &'static str,
    status_color: &'static str,
    result_summary: String,
    log_path: String,
    backup_id: String,
    destination_id: String,
    destination_name: String,
}

fn build_run_detail_header_fields(
    run: &Run,
    backup_name: Option<&str>,
    dest_name: &str,
    lookup_backup_name: &dyn Fn(&BackupId) -> Option<String>,
) -> RunDetailHeaderFields {
    let title = run_detail_title(run);
    let (status_text, status_icon, status_color) = run_status(run);
    let dur = run
        .duration_ms()
        .map_or_else(|| String::from("–"), format_duration_ms);
    let status_line = format!("{status_text} · {dur}");
    let subtitle = run_detail_subtitle(run, backup_name, dest_name);
    let result_summary = run_result_summary(run, lookup_backup_name, dest_name);
    let log_path = run
        .log_path()
        .map_or_default(|p| p.to_string_lossy().into_owned());
    let backup_id = run.backup_id().map_or_default(|b| b.as_str().to_string());
    let destination_id = run.destination_id().as_str().to_string();
    let destination_name = dest_name.to_string();
    RunDetailHeaderFields {
        title,
        status_line,
        subtitle,
        status_icon,
        status_color,
        result_summary,
        log_path,
        backup_id,
        destination_id,
        destination_name,
    }
}

fn cached_run_detail_header(state: &DaemonStateDto, run_id: &str) -> Option<RunDetailHeaderFields> {
    let run = state
        .recent_runs
        .iter()
        .find(|r| r.id().as_str() == run_id)?;
    let backup_name_of = |bid: &BackupId| {
        state
            .backups
            .iter()
            .find(|b| &b.backup.id == bid)
            .map(|b| b.backup.name.clone())
    };
    let backup_name = run.backup_id().and_then(backup_name_of);
    let dest_name = state
        .destinations
        .iter()
        .find(|d| &d.destination.id == run.destination_id())
        .map_or_else(
            || crate::i18n::tr(&kestic_i18n::messages::deleted_destination_message()),
            |d| d.destination.name.clone(),
        );
    Some(build_run_detail_header_fields(
        run,
        backup_name.as_deref(),
        &dest_name,
        &backup_name_of,
    ))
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
            Err(ScheduleDraftError::MinIntervalHoursOutOfRange) => (
                "interval",
                i18n("Interval must be between %1 and %2 hours.").subs(&[
                    &ON_CONNECT_MIN_INTERVAL_HOURS_RANGE.start().to_string(),
                    &ON_CONNECT_MIN_INTERVAL_HOURS_RANGE.end().to_string(),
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

impl crate::gui_helpers::GuiHelpersRust {
    /// Returns the status icon name for `run_id` from the cached daemon state, or empty if
    /// unavailable.
    pub(crate) fn run_status_icon(&self, run_id: &QString) -> QString {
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

    pub(crate) fn copy_to_clipboard(&self, text: &QString) {
        qt_bridge::ffi::copy_to_clipboard(&text.to_string());
    }

    pub(crate) fn home_dir(&self) -> QString {
        let home = env::var("HOME").unwrap_or_else(|_| "/home".to_string());
        QString::from(&home)
    }

    pub(crate) fn shorten_home_path(&self, path: &QString) -> QString {
        let shortened = kestic_core::mount::shorten_home(&path.to_string());
        QString::from(&shortened)
    }

    pub(crate) fn recovery_action_label(&self, action_code: &QString) -> QString {
        let label = match kestic_core::restic::RecoveryAction::parse(&action_code.to_string()) {
            Some(action) => crate::i18n::tr(&action.label_message()),
            None => crate::i18n::tr(&Label::Retry.message()),
        };
        QString::from(&label)
    }

    pub(crate) fn today_iso_date(&self) -> QString {
        QString::from(&cached_today_iso_date())
    }

    pub(crate) fn validate_schedule_json(&self, schedule_json: &QString) -> QString {
        QString::from(&validate_schedule_json_reply(&schedule_json.to_string()).to_string())
    }

    pub(crate) fn preview_schedule_slots_json(&self, schedule_json: &QString) -> QString {
        let Ok(schedule) = serde_json::from_str::<Schedule>(&schedule_json.to_string()) else {
            return QString::from("[]");
        };
        if schedule.validate().is_err() {
            return QString::from("[]");
        }
        let slots = preview_next_schedule_slots(&schedule, cached_daemon_now());
        QString::from(&json_or(&slots, "[]"))
    }

    pub(crate) fn format_maintenance_summary_json(&self, maintenance_json: &QString) -> QString {
        let Ok(maint) = serde_json::from_str::<MaintenanceSchedule>(&maintenance_json.to_string())
        else {
            return QString::from("");
        };
        QString::from(&format_maintenance_summary(&maint))
    }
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

        let bad_on_connect = serde_json::json!({
            "kind": "on_connect",
            "min_interval_hours": 0,
        })
        .to_string();
        let bad_reply = validate_schedule_json_reply(&bad_on_connect);
        assert_eq!(bad_reply["field"], "interval");
        assert!(!bad_reply["message"].as_str().unwrap_or_default().is_empty());
    }

    fn test_state(
        backups: &[kestic_daemon::dbus_api::BackupSummaryDto],
        destinations: &[kestic_daemon::dbus_api::DestinationSummaryDto],
        recent_runs: &[Run],
    ) -> DaemonStateDto {
        serde_json::from_value(serde_json::json!({
            "daemon_version": "0.0.0",
            "daemon_build_commit": "",
            "has_config_file": true,
            "config_load_error": null,
            "config": kestic_core::config::AppConfig::default(),
            "restic_status": {
                "valid": true,
                "binary_path": "/usr/bin/restic",
                "version": "0.18.0",
                "error_kind": null,
                "found_version": null,
                "detail": null,
                "path_problem": null,
                "source": "automatic",
                "system": null,
                "app_managed": null,
                "offer_switch_to_system": false,
                "install_id": null
            },
            "secret_store_status": {
                "available": true,
                "locked": false,
                "detail": null
            },
            "blocking": null,
            "overall": {
                "kind": "ok",
                "tray_status": "Passive",
                "overlay_icon": "",
                "failed_count": 0,
                "warning_count": 0,
                "overdue_count": 0,
                "running_count": 0,
                "waiting_count": 0,
                "paused": false,
                "now_unix": 0,
                "paused_since_unix": null,
                "paused_until_unix": null,
                "next_scheduled_backup_name": null,
                "next_scheduled_at_unix": null,
                "active_run_progress": null,
                "backups_have_attention": false,
                "destinations_have_attention": false
            },
            "backups": backups,
            "destinations": destinations,
            "recent_runs": recent_runs,
            "active_mounts": []
        }))
        .expect("deserialize DaemonStateDto")
    }

    fn test_backup_summary(
        backup: kestic_core::model::Backup,
        dest_name: &str,
    ) -> kestic_daemon::dbus_api::BackupSummaryDto {
        use kestic_daemon::dbus_api::BackupAvailabilityDto;
        let bid = backup.id.as_str().to_string();
        kestic_daemon::dbus_api::BackupSummaryDto {
            backup,
            revision: "1".to_string(),
            destination_name: dest_name.to_string(),
            last_run: None,
            active_run: None,
            availability: BackupAvailabilityDto {
                backup_id: bid,
                source_available: true,
                destination_available: true,
                available: true,
                blocked_reason: None,
                source_status: None,
            },
            has_error: false,
            is_overdue: false,
            error_action: None,
            error_kind: None,
            error_detail: None,
            error_exit_code: None,
            unreadable_files: Vec::new(),
            pending_forget: false,
            nested_warnings: Vec::new(),
            exclude_lint_warnings: Vec::new(),
            is_paused: false,
            paused_since_unix: None,
            paused_until_unix: None,
            next_scheduled_at_unix: None,
            pending_primary_code: None,
            pending_reason_codes: Vec::new(),
            pending_retry_at_unix: None,
            missed_slots_count: 0,
            last_success_at_unix: None,
            last_snapshot_missing: false,
            has_unmet_run_condition: false,
            unmet_run_conditions: Vec::new(),
            battery_percent: None,
            meta_pending: false,
        }
    }

    fn test_dest_summary(
        dest: kestic_core::model::Destination,
    ) -> kestic_daemon::dbus_api::DestinationSummaryDto {
        use kestic_daemon::dbus_api::DestinationAvailabilityDto;
        let did = dest.id.as_str().to_string();
        kestic_daemon::dbus_api::DestinationSummaryDto {
            destination: dest,
            revision: "1".to_string(),
            backup_count: 1,
            availability: DestinationAvailabilityDto {
                destination_id: did,
                reachable: true,
                detail: None,
                checked_at_unix: 0,
            },
            password_rejected: false,
            has_stale_lock: false,
            has_problem: false,
            next_prune_at_unix: None,
            next_check_at_unix: None,
            last_prune_at_unix: None,
            last_check_at_unix: None,
            last_maintenance_run: None,
            maintenance_running: false,
            pending_forget_count: 0,
            stale_lock_count: 0,
            maintenance_pending_reason: None,
            maintenance_retry_at_unix: None,
            repository_id: None,
            repository_format_version: None,
            busy: false,
            last_connected_at_unix: None,
            recovery_kit_last_tested_at_unix: None,
            uuid_mismatch: false,
        }
    }

    /// Issue #677: `cached_run_detail_header` pre-populates all header and summary fields from
    /// `DaemonStateDto::recent_runs` identically to `build_run_detail_header_fields`.
    #[test]
    fn issue_677_cached_run_detail_header_populates_backup_run_fields() {
        use kestic_core::clock::FakeClock;
        use kestic_core::model::{Backup, Destination, DestinationKind, RunStats, Source};
        use std::path::PathBuf;
        use time::macros::datetime;

        let clock = FakeClock::new(datetime!(2026-12-19 08:30:00 UTC));
        let dest = Destination::new(
            "NAS",
            DestinationKind::Local {
                path: PathBuf::from("/srv/nas"),
            },
        )
        .expect("dest");
        let backup =
            Backup::new("Alpha", Source::folder("/home/u/alpha"), dest.id.clone()).expect("backup");
        let mut run = Run::new_backup(&clock, &backup).expect("run");
        run.set_log_path(Some(PathBuf::from("/tmp/alpha.log")));
        run.set_backup_stats(RunStats {
            files_new: 2,
            files_changed: 1,
            files_unmodified: 5,
            dirs_new: 0,
            dirs_changed: 0,
            dirs_unmodified: 0,
            data_added: 1024,
            total_files_processed: 8,
            total_bytes_processed: 4096,
            snapshot_id: None,
        })
        .expect("stats");
        clock.advance(std::time::Duration::from_secs(4));
        run.finish_ok(&clock, Some(0)).expect("finish_ok");

        let run_id = run.id().as_str().to_string();
        let backup_id = backup.id.as_str().to_string();
        let dest_id = dest.id.as_str().to_string();
        let state = test_state(
            &[test_backup_summary(backup.clone(), "NAS")],
            &[test_dest_summary(dest)],
            &[run.clone()],
        );

        let cached = cached_run_detail_header(&state, &run_id).expect("cached header");
        let expected = build_run_detail_header_fields(&run, Some("Alpha"), "NAS", &|bid| {
            (bid == &backup.id).then(|| "Alpha".to_string())
        });
        assert_eq!(cached, expected);
        assert!(!cached.title.is_empty());
        assert!(
            cached.title.starts_with("Run on "),
            "title={}",
            cached.title
        );
        assert_eq!(cached.status_icon, "state-ok");
        assert_eq!(cached.status_color, "positive");
        assert!(
            cached.status_line.contains("4 s"),
            "status_line={}",
            cached.status_line
        );
        assert!(
            cached.subtitle.contains("Alpha"),
            "subtitle={}",
            cached.subtitle
        );
        assert!(!cached.result_summary.is_empty());
        assert_eq!(cached.backup_id, backup_id);
        assert_eq!(cached.destination_id, dest_id);
        assert_eq!(cached.destination_name, "NAS");
        assert_eq!(cached.log_path, "/tmp/alpha.log");
    }

    /// Issue #677: maintenance runs whose destination was removed fall back to the localized
    /// deleted-destination name and still render the maintenance title synchronously.
    #[test]
    fn issue_677_cached_run_detail_header_handles_deleted_destination() {
        use kestic_core::clock::FakeClock;
        use kestic_core::model::DestinationId;
        use time::macros::datetime;

        let clock = FakeClock::new(datetime!(2026-12-19 08:30:00 UTC));
        let missing_dest = DestinationId::generate().expect("missing_dest");
        let missing_dest_id = missing_dest.as_str().to_string();
        let mut run = Run::new_maintenance(&clock, missing_dest).expect("maint run");
        run.finish_ok(&clock, Some(0)).expect("finish_ok");
        let run_id = run.id().as_str().to_string();

        let state = test_state(&[], &[], &[run]);
        let cached = cached_run_detail_header(&state, &run_id).expect("cached header");
        let deleted_name = crate::i18n::tr(&kestic_i18n::messages::deleted_destination_message());

        assert!(
            cached.title.starts_with("Maintenance on "),
            "title={}",
            cached.title
        );
        assert_eq!(cached.subtitle, deleted_name);
        assert_eq!(cached.backup_id, "");
        assert_eq!(cached.destination_id, missing_dest_id);
        assert_eq!(cached.destination_name, deleted_name);
    }

    /// Issue #735: maintenance runs populate `destination_id` and `destination_name` even though
    /// `backup_id` is empty.
    #[test]
    fn issue_735_cached_run_detail_header_populates_maintenance_destination() {
        use kestic_core::clock::FakeClock;
        use kestic_core::model::{Destination, DestinationKind};
        use std::path::PathBuf;
        use time::macros::datetime;

        let clock = FakeClock::new(datetime!(2026-12-19 08:30:00 UTC));
        let dest = Destination::new(
            "Archive",
            DestinationKind::Local {
                path: PathBuf::from("/srv/archive"),
            },
        )
        .expect("dest");
        let dest_id = dest.id.as_str().to_string();
        let mut run = Run::new_maintenance(&clock, dest.id.clone()).expect("maint run");
        run.finish_ok(&clock, Some(0)).expect("finish_ok");
        let run_id = run.id().as_str().to_string();

        let state = test_state(&[], &[test_dest_summary(dest)], &[run]);
        let cached = cached_run_detail_header(&state, &run_id).expect("cached header");

        assert_eq!(cached.backup_id, "");
        assert_eq!(cached.destination_id, dest_id);
        assert_eq!(cached.destination_name, "Archive");
    }

    /// Issue #735: unassigned restore runs populate `destination_id` and `destination_name` even
    /// though `backup_id` is empty.
    #[test]
    fn issue_735_cached_run_detail_header_populates_unassigned_restore_destination() {
        use kestic_core::clock::FakeClock;
        use kestic_core::model::{Destination, DestinationKind};
        use std::path::PathBuf;
        use time::macros::datetime;

        let clock = FakeClock::new(datetime!(2026-12-19 08:30:00 UTC));
        let dest = Destination::new(
            "Vault",
            DestinationKind::Local {
                path: PathBuf::from("/srv/vault"),
            },
        )
        .expect("dest");
        let dest_id = dest.id.as_str().to_string();
        let mut run = Run::new_restore(&clock, dest.id.clone(), None).expect("restore run");
        run.finish_error(
            &clock,
            Some(11),
            Some(kestic_i18n::codes::ErrorKind::Locked),
        )
        .expect("finish_error");
        let run_id = run.id().as_str().to_string();

        let state = test_state(&[], &[test_dest_summary(dest)], &[run]);
        let cached = cached_run_detail_header(&state, &run_id).expect("cached header");

        assert_eq!(cached.backup_id, "");
        assert_eq!(cached.destination_id, dest_id);
        assert_eq!(cached.destination_name, "Vault");
    }

    /// Issue #677: unknown run IDs return `None` so `prepare_run_detail` clears header fields.
    #[test]
    fn issue_677_cached_run_detail_header_returns_none_for_unknown_run() {
        let state = test_state(&[], &[], &[]);
        assert_eq!(cached_run_detail_header(&state, "missing-run-id"), None);
    }
}
