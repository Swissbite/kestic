// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The editor pages' fields through `core`: retention, schedule, exclude rules and maintenance
//! read their fields from a saved value, and learn what their current fields stand for.

use super::qobject;
use crate::backup::dto_builders::json_or;
use crate::backup::retention_timeline_view::{
    PreviewSnapshotInput, TimelineSource, preview_result_of, timeline_view,
};
use crate::backup::summary_texts::format_bytes;
use crate::i18n::{i18n, tr};
use crate::qt_bridge::ffi::format_count;
use crate::time_texts::{cached_daemon_now, cached_today_iso_date};
use cxx_qt_lib::QString;
use kestic_core::excludes::form::{
    ExcludeForm, apply_lint_fix_warning, elide_action_param, line_numbers_text, remove_folder_at,
};
use kestic_core::excludes::{find_other_repositories_in_source, own_repository_exclude_rule};
use kestic_core::keys::password::{PasswordProblem, check_password};
use kestic_core::maintenance::PrunePreviewSummary;
use kestic_core::maintenance_form::MaintenanceForm;
use kestic_core::model::{
    DestinationId, ExcludeRules, MaintenanceSchedule, RetentionPolicy, Schedule,
    UntaggedRetentionConfig,
};
use kestic_core::mount::current_home_dir;
use kestic_core::retention::form::{RetentionForm, UntaggedRetentionForm};
use kestic_core::retention::hourly_rule_meets_slower_schedule_draft;
use kestic_core::retention::timeline::{example_timeline_for_schedule, preview_timeline};
use kestic_core::schedule::RunConditions;
use kestic_core::schedule::form::{
    RunConditionsForm, ScheduleDraft, ScheduleForm, schedule_frequency_index,
    toggle_weekday_in_json,
};
use kestic_core::schedule::scheduler::TimezoneSpec;
use kestic_core::sync::LockUnpoisoned;
use kestic_i18n::codes::ServiceErrorCode;
use kestic_i18n::messages::{Message, PASSWORD_TOO_LONG};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::path::Path;
use std::pin::Pin;

/// `json` read as `T`; `None` when it is not one.
fn parsed<T: DeserializeOwned>(json: &QString) -> Option<T> {
    serde_json::from_str(&json.to_string()).ok()
}

/// `value` as JSON for QML.
fn to_qml<T: Serialize>(value: &T) -> QString {
    QString::from(&json_or(value, "{}"))
}

/// A saved retention policy; one that cannot be read has no rules.
fn saved_policy(json: &QString) -> RetentionPolicy {
    parsed(json).unwrap_or_else(RetentionPolicy::empty)
}

/// A saved schedule; one that cannot be read runs daily at 12:00.
fn saved_schedule(json: &QString) -> Schedule {
    parsed(json).unwrap_or_else(Schedule::default_scheduled)
}

/// A count of 0 or below from QML (the global threshold) as 0.
fn threshold(value: i32) -> u32 {
    u32::try_from(value).unwrap_or(0)
}

fn hourly_hint_applies(policy_json: &str, schedule_json: &str) -> bool {
    let policy: RetentionPolicy =
        serde_json::from_str(policy_json).unwrap_or_else(|_| RetentionPolicy::empty());
    let Ok(schedule) = serde_json::from_str::<ScheduleDraft>(schedule_json) else {
        return false;
    };
    hourly_rule_meets_slower_schedule_draft(&policy, &schedule)
}

impl qobject::KesticApp {
    /// The fields after loading `schedule_json` with its threshold over the current fields
    /// `form_json` (empty: the fields the editor starts with).
    pub(super) fn schedule_form_json(
        &self,
        schedule_json: &QString,
        overdue_threshold: i32,
        form_json: &QString,
    ) -> QString {
        let base = if form_json.is_empty() {
            Some(ScheduleForm::default())
        } else {
            parsed::<ScheduleForm>(form_json)
        };
        match base {
            Some(form) => to_qml(&form.load(
                &saved_schedule(schedule_json),
                threshold(overdue_threshold),
                &cached_today_iso_date(),
                threshold(*self.default_overdue_threshold()),
            )),
            None => QString::from("{}"),
        }
    }

    pub(super) fn plan_exclude_folder_import(
        self: Pin<&mut Self>,
        folders_json: &QString,
        lines_text: &QString,
    ) -> i32 {
        let folders: Vec<String> = parsed(folders_json).unwrap_or_default();
        let lines = lines_text.to_string();
        self.run_background_answer(super::Lane::Alone, move || {
            let home = current_home_dir();
            let plan = kestic_core::excludes::plan_exclude_folder_import(
                &folders,
                &lines,
                home.as_deref(),
            );
            (true, json_or(&plan, "{}"))
        })
    }

    pub(super) fn apply_exclude_folder_import(
        self: Pin<&mut Self>,
        folders_json: &QString,
        lines_text: &QString,
        selected_lines_json: &QString,
    ) -> i32 {
        let folders: Vec<String> = parsed(folders_json).unwrap_or_default();
        let lines = lines_text.to_string();
        let selected: Vec<usize> = parsed(selected_lines_json).unwrap_or_default();
        self.run_background_answer(super::Lane::Alone, move || {
            let home = current_home_dir();
            let (new_folders, new_lines_text) = kestic_core::excludes::apply_exclude_folder_import(
                &folders,
                &lines,
                &selected,
                home.as_deref(),
            );
            #[derive(serde::Serialize)]
            struct ImportAppliedDto {
                folders: Vec<String>,
                lines_text: String,
            }
            (
                true,
                json_or(
                    &ImportAppliedDto {
                        folders: new_folders,
                        lines_text: new_lines_text,
                    },
                    "{}",
                ),
            )
        })
    }

    fn lookup_backup_for_cleanup(id: &str) -> Result<Option<kestic_core::model::Backup>, ()> {
        if id.trim().is_empty() {
            return Ok(None);
        }
        let guard = crate::state_cache::shared_state().lock_unpoisoned();
        match guard
            .state
            .as_ref()
            .and_then(|s| s.backups.iter().find(|b| b.backup.id.as_str() == id))
        {
            Some(b) => Ok(Some(b.backup.clone())),
            None => Err(()),
        }
    }

    pub(super) fn scan_missing_exclude_folders(
        self: Pin<&mut Self>,
        backup_id: &QString,
        source_path: &QString,
        folders_json: &QString,
        lines_text: &QString,
        ignore_case: bool,
    ) -> i32 {
        let lookup = Self::lookup_backup_for_cleanup(&backup_id.to_string());
        let source = source_path.to_string();
        let Some(folders) = parsed::<Vec<String>>(folders_json) else {
            return self.run_background_answer(super::Lane::Alone, || (false, String::new()));
        };
        let lines = lines_text.to_string();
        self.run_background_answer(super::Lane::Alone, move || {
            let home = current_home_dir();
            let plan = match lookup {
                Err(()) => kestic_core::excludes::MissingExcludeFoldersPlan::default(),
                Ok(Some(b)) => kestic_core::excludes::scan_missing_exclude_folders_for_backup(
                    &b,
                    &folders,
                    &lines,
                    home.as_deref(),
                    &kestic_core::mount::SystemMountInspector,
                    ignore_case,
                ),
                Ok(None) => kestic_core::excludes::scan_missing_exclude_folders(
                    std::path::Path::new(&source),
                    &folders,
                    &lines,
                    home.as_deref(),
                    ignore_case,
                ),
            };
            (true, json_or(&plan, "{}"))
        })
    }

    pub(super) fn apply_missing_exclude_cleanup(
        self: Pin<&mut Self>,
        backup_id: &QString,
        source_path: &QString,
        folders_json: &QString,
        lines_text: &QString,
        selected_json: &QString,
        ignore_case: bool,
    ) -> i32 {
        #[derive(serde::Deserialize, Default)]
        struct CleanupSelectedDto {
            #[serde(default)]
            folder_indices: Vec<usize>,
            #[serde(default)]
            line_numbers: Vec<usize>,
        }
        let lookup = Self::lookup_backup_for_cleanup(&backup_id.to_string());
        let source = source_path.to_string();
        let Some(folders) = parsed::<Vec<String>>(folders_json) else {
            return self.run_background_answer(super::Lane::Alone, || (false, String::new()));
        };
        let lines = lines_text.to_string();
        let selected: CleanupSelectedDto = parsed(selected_json).unwrap_or_default();
        self.run_background_answer(super::Lane::Alone, move || {
            let home = current_home_dir();
            let (new_folders, new_lines_text) = match lookup {
                Err(()) => (folders, lines),
                Ok(Some(b)) => kestic_core::excludes::apply_missing_exclude_cleanup_for_backup(
                    &b,
                    &folders,
                    &lines,
                    (&selected.folder_indices, &selected.line_numbers),
                    home.as_deref(),
                    &kestic_core::mount::SystemMountInspector,
                    ignore_case,
                ),
                Ok(None) => kestic_core::excludes::apply_missing_exclude_cleanup(
                    std::path::Path::new(&source),
                    &folders,
                    &lines,
                    &selected.folder_indices,
                    &selected.line_numbers,
                    home.as_deref(),
                    ignore_case,
                ),
            };
            #[derive(serde::Serialize)]
            struct CleanupAppliedDto {
                folders: Vec<String>,
                lines_text: String,
            }
            (
                true,
                json_or(
                    &CleanupAppliedDto {
                        folders: new_folders,
                        lines_text: new_lines_text,
                    },
                    "{}",
                ),
            )
        })
    }
}

/// The lines the confirmation shows for a prune preview; `None`: the preview failed.
fn prune_preview_text(summary: Option<PrunePreviewSummary>) -> String {
    let Some(summary) = summary else {
        return i18n("The preview could not read the repository. It may be unreachable or locked.")
            .to_string();
    };
    let mut parts = Vec::new();
    if let Some(n) = summary.delete_packs {
        let count = format_count(i64::try_from(n).unwrap_or(i64::MAX));
        parts.push(i18n("Data blocks to remove: %1").subs(&[&count]));
    }
    if let Some(n) = summary.keep_packs {
        let count = format_count(i64::try_from(n).unwrap_or(i64::MAX));
        parts.push(i18n("Data blocks to keep: %1").subs(&[&count]));
    }
    if let Some(bytes) = summary.freed_bytes() {
        let size = format_bytes(bytes);
        parts.push(i18n("Space to free: %1").subs(&[&size]));
    }
    if parts.is_empty() {
        parts.push(i18n("The preview reported no data to remove.").to_string());
    }
    parts.join("\n")
}

impl crate::gui_helpers::GuiHelpersRust {
    /// Why `core` refuses an entered password (whitespace at its edges, control character, or
    /// exceeding 1024 bytes), in the GUI language; empty when it is accepted.
    pub(crate) fn password_problem(&self, password: &QString) -> QString {
        match check_password(&password.to_string()) {
            Ok(()) => QString::default(),
            Err(PasswordProblem::TooLong) => QString::from(&tr(&Message::new(PASSWORD_TOO_LONG))),
            Err(_) => QString::from(&tr(&ServiceErrorCode::InvalidPassword.message())),
        }
    }

    pub(crate) fn retention_form_json(&self, policy_json: &QString) -> QString {
        to_qml(&RetentionForm::from_policy(&saved_policy(policy_json)))
    }

    pub(crate) fn retention_form_state(
        &self,
        form_json: &QString,
        saved_json: &QString,
    ) -> QString {
        match parsed::<RetentionForm>(form_json) {
            Some(form) => to_qml(&form.state(&saved_policy(saved_json))),
            None => QString::from("{}"),
        }
    }

    /// Whether `policy_json` configures an hourly retention rule while `schedule_json` runs less
    /// often than once per hour.
    pub(crate) fn hourly_rule_meets_slower_schedule(
        &self,
        policy_json: &QString,
        schedule_json: &QString,
    ) -> bool {
        hourly_hint_applies(&policy_json.to_string(), &schedule_json.to_string())
    }

    /// The timeline of the rules `policy_json` on `schedule_json` over two years, as the
    /// retention page draws it.
    pub(crate) fn retention_timeline_example(
        &self,
        policy_json: &QString,
        schedule_json: &QString,
    ) -> QString {
        let policy = saved_policy(policy_json);
        let schedule = saved_schedule(schedule_json);
        let timeline = example_timeline_for_schedule(
            &policy,
            &schedule,
            cached_daemon_now(),
            &TimezoneSpec::System,
        );
        to_qml(&timeline_view(
            &timeline,
            &policy,
            TimelineSource::Example(&schedule),
        ))
    }

    /// The timeline of a retention preview: its rows `snapshots_json` (time, action and reasons
    /// as restic writes them) with the previewed rules `policy_json`.
    pub(crate) fn retention_timeline_preview(
        &self,
        snapshots_json: &QString,
        policy_json: &QString,
    ) -> QString {
        let rows: Vec<PreviewSnapshotInput> = parsed(snapshots_json).unwrap_or_default();
        let policy = saved_policy(policy_json);
        let timeline = preview_timeline(
            &preview_result_of(&rows),
            &policy,
            cached_daemon_now(),
            &TimezoneSpec::System,
        );
        to_qml(&timeline_view(&timeline, &policy, TimelineSource::Preview))
    }

    pub(crate) fn schedule_form_state(
        &self,
        form_json: &QString,
        saved_json: &QString,
        saved_overdue_threshold: i32,
    ) -> QString {
        match parsed::<ScheduleForm>(form_json) {
            Some(form) => to_qml(&form.state(
                &saved_schedule(saved_json),
                threshold(saved_overdue_threshold),
                &cached_today_iso_date(),
            )),
            None => QString::from("{}"),
        }
    }

    pub(crate) fn exclude_form_json(&self, excludes_json: &QString) -> QString {
        to_qml(&ExcludeForm::from_rules(
            &parsed(excludes_json).unwrap_or_default(),
        ))
    }

    pub(crate) fn exclude_form_state(&self, form_json: &QString, saved_json: &QString) -> QString {
        match parsed::<ExcludeForm>(form_json) {
            Some(form) => {
                to_qml(&form.state(&parsed::<ExcludeRules>(saved_json).unwrap_or_default()))
            }
            None => QString::from("{}"),
        }
    }

    /// Returns the automatic normalized folder exclude rule when `backup_id`'s own local
    /// destination repository lies inside its source; empty otherwise.
    pub(crate) fn auto_exclude_for_backup(&self, backup_id: &QString) -> QString {
        let id = backup_id.to_string();
        let guard = crate::state_cache::shared_state().lock_unpoisoned();
        let Some(state) = guard.state.as_ref() else {
            return QString::default();
        };
        let Some(b) = state.backups.iter().find(|b| b.backup.id.as_str() == id) else {
            return QString::default();
        };
        let Some(d) = state
            .destinations
            .iter()
            .find(|d| d.destination.id == b.backup.destination_id)
        else {
            return QString::default();
        };
        let home = current_home_dir();
        own_repository_exclude_rule(&b.backup.source.path, &d.destination, home.as_deref())
            .map_or_else(QString::default, |rule| QString::from(&rule))
    }

    /// Returns JSON array of other local Kestic destinations whose repository lies inside
    /// `source_path` and is not already excluded by `excludes_json` (or `backup_id`'s saved
    /// excludes when `excludes_json` is empty).
    pub(crate) fn source_repositories_in_path(
        &self,
        backup_id: &QString,
        source_path: &QString,
        own_destination_id: &QString,
        excludes_json: &QString,
    ) -> QString {
        let raw_path = source_path.to_string();
        let trimmed = raw_path.trim();
        if trimmed.is_empty() {
            return QString::from("[]");
        }
        let guard = crate::state_cache::shared_state().lock_unpoisoned();
        let Some(state) = guard.state.as_ref() else {
            return QString::from("[]");
        };
        let destinations: Vec<_> = state
            .destinations
            .iter()
            .map(|d| d.destination.clone())
            .collect();
        let own_id_str = own_destination_id.to_string();
        let own_id = (!own_id_str.trim().is_empty())
            .then(|| DestinationId::parse(own_id_str.trim()).ok())
            .flatten();
        let excludes = if !excludes_json.is_empty() {
            parsed::<ExcludeRules>(excludes_json)
        } else {
            let b_id = backup_id.to_string();
            state
                .backups
                .iter()
                .find(|b| b.backup.id.as_str() == b_id)
                .map(|b| b.backup.excludes.clone())
        };
        let home = current_home_dir();
        let matches = find_other_repositories_in_source(
            Path::new(trimmed),
            own_id.as_ref(),
            &destinations,
            excludes.as_ref(),
            home.as_deref(),
        );
        QString::from(&json_or(&matches, "[]"))
    }

    pub(crate) fn exclude_lint_fix(&self, lines_text: &QString, warning_json: &QString) -> QString {
        let Some(warning) = parsed::<kestic_core::excludes::ExcludeLintWarning>(warning_json)
        else {
            return lines_text.clone();
        };
        QString::from(&apply_lint_fix_warning(&lines_text.to_string(), &warning))
    }

    pub(crate) fn maintenance_form_json(&self, maintenance_json: &QString) -> QString {
        to_qml(&MaintenanceForm::from_schedule(
            &parsed(maintenance_json).unwrap_or_default(),
        ))
    }

    pub(crate) fn maintenance_form_state(
        &self,
        form_json: &QString,
        saved_json: &QString,
    ) -> QString {
        match parsed::<MaintenanceForm>(form_json) {
            Some(form) => {
                to_qml(&form.state(&parsed::<MaintenanceSchedule>(saved_json).unwrap_or_default()))
            }
            None => QString::from("{}"),
        }
    }

    pub(crate) fn untagged_retention_form_json(&self, saved_json: &QString) -> QString {
        to_qml(&UntaggedRetentionForm::from_config(
            &parsed(saved_json).unwrap_or_default(),
        ))
    }

    pub(crate) fn untagged_retention_form_state(
        &self,
        form_json: &QString,
        saved_json: &QString,
    ) -> QString {
        match parsed::<UntaggedRetentionForm>(form_json) {
            Some(form) => to_qml(
                &form.state(&parsed::<UntaggedRetentionConfig>(saved_json).unwrap_or_default()),
            ),
            None => QString::from("{}"),
        }
    }

    pub(crate) fn run_conditions_form_json(&self, saved_json: &QString) -> QString {
        to_qml(&RunConditionsForm::from_conditions(
            &parsed(saved_json).unwrap_or_default(),
        ))
    }

    pub(crate) fn run_conditions_form_state(
        &self,
        form_json: &QString,
        saved_json: &QString,
        network_destination: bool,
    ) -> QString {
        match parsed::<RunConditionsForm>(form_json) {
            Some(form) => to_qml(&form.state(
                &parsed::<RunConditions>(saved_json).unwrap_or_default(),
                network_destination,
            )),
            None => QString::from("{}"),
        }
    }

    /// The prune preview `summary_json` as text lines; empty or unreadable: the preview failed.
    pub(crate) fn maintenance_preview_text(&self, summary_json: &QString) -> QString {
        QString::from(&prune_preview_text(parsed(summary_json)))
    }

    pub(crate) fn command_lines_for_wrap(&self, text: &QString) -> QString {
        to_qml(&kestic_core::restic::command_lines_for_wrap(
            &text.to_string(),
        ))
    }

    pub(crate) fn elide_action_param(&self, raw: &QString) -> QString {
        QString::from(&elide_action_param(&raw.to_string()))
    }

    pub(crate) fn line_numbers_text(&self, line_count: i32) -> QString {
        QString::from(&line_numbers_text(line_count))
    }

    pub(crate) fn remove_exclude_folder_at(&self, folders_json: &QString, index: i32) -> QString {
        QString::from(&remove_folder_at(&folders_json.to_string(), index))
    }

    pub(crate) fn exclude_unchecked_options_text(&self, keys_json: &QString) -> QString {
        let keys: Vec<String> = parsed(keys_json).unwrap_or_default();
        let names: Vec<String> = keys
            .iter()
            .filter_map(|k| match k.as_str() {
                "marker_files" => Some(i18n("marker files").to_string()),
                "exclude_caches" => Some(i18n("cache folders (CACHEDIR.TAG)").to_string()),
                "size_limit" => Some(i18n("the size limit").to_string()),
                "other_file_systems" => Some(i18n("other file systems").to_string()),
                _ => None,
            })
            .collect();
        if names.is_empty() {
            QString::default()
        } else {
            let joined = names.join(", ");
            QString::from(&i18n("Not checked by this test: %1.").subs(&[&joined]))
        }
    }

    pub(crate) fn exclude_test_path_result_text(&self, result_json: &QString) -> QString {
        #[derive(serde::Deserialize, Default)]
        #[serde(default)]
        struct TestPathResult {
            included: bool,
            matched_rule: Option<String>,
            matched_line: Option<usize>,
        }
        let Some(res) = parsed::<TestPathResult>(result_json) else {
            return QString::default();
        };
        if res.included {
            return QString::from(&i18n("Will be backed up.").to_string());
        }
        let rule_label = res.matched_rule.unwrap_or_default();
        if let Some(line) = res.matched_line
            && line > 0
        {
            let line_str = line.to_string();
            QString::from(&i18n("Excluded by line %1 (%2).").subs(&[&line_str, &rule_label]))
        } else {
            QString::from(&i18n("Excluded by rule: %1").subs(&[&rule_label]))
        }
    }

    pub(crate) fn toggle_schedule_weekday(
        &self,
        weekdays_json: &QString,
        key: &QString,
    ) -> QString {
        QString::from(&toggle_weekday_in_json(
            &weekdays_json.to_string(),
            &key.to_string(),
        ))
    }

    pub(crate) fn schedule_frequency_index(&self, kind: &QString) -> i32 {
        schedule_frequency_index(&kind.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::hourly_hint_applies;

    #[test]
    fn hourly_hint_json_edge_cases() {
        assert!(!hourly_hint_applies("", ""));
        assert!(!hourly_hint_applies(
            "{bad",
            r#"{"kind":"daily","hour":12,"minute":0}"#
        ));
        assert!(!hourly_hint_applies(r#"{"keep_hourly":24}"#, "{bad"));
        assert!(hourly_hint_applies(
            r#"{"keep_within_hourly":"48h"}"#,
            r#"{"kind":"daily","hour":12,"minute":0}"#
        ));
        assert!(hourly_hint_applies(
            r#"{"keep_hourly":"unlimited"}"#,
            r#"{"kind":"weekly","weekday":7,"hour":12,"minute":0}"#
        ));
        assert!(!hourly_hint_applies(
            r#"{"keep_hourly":"unlimited"}"#,
            r#"{"kind":"every_n_hours","interval_hours":1}"#
        ));
    }

    const CHILD: &str = "KESTIC_TEST_FORMS_CHILD";

    fn run_child(name: &str, lc_all: Option<&str>, lang: &str) {
        let dev_locale_dir = std::path::PathBuf::from(env!("KESTIC_DEV_LOCALE_DIR"));
        let data_root = dev_locale_dir
            .parent()
            .expect("KESTIC_DEV_LOCALE_DIR has parent data root");
        let exe = std::env::current_exe().expect("test binary");
        let child_tag = lc_all.map_or_else(|| format!("ki18n:{lang}"), str::to_owned);
        let mut cmd = std::process::Command::new(exe);
        cmd.args(["--exact", name, "--nocapture", "--test-threads=1"])
            .env(CHILD, &child_tag)
            .env("XDG_DATA_DIRS", data_root)
            .env("LANG", "en_US.UTF-8")
            .env("LANGUAGE", lang)
            .env_remove("LC_ALL")
            .env_remove("LC_MESSAGES");
        if let Some(lc) = lc_all {
            cmd.env("LC_ALL", lc);
        }
        let output = cmd.output().expect("child test");
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(
            output.status.success() && stdout.contains("1 passed"),
            "child with {child_tag}/{lang} failed: {stdout}{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn ac_632_prune_preview_formats_size_and_counts_by_locale() {
        let Some(locale) = std::env::var_os(CHILD) else {
            for (lc_all, lang) in [
                (Some("en_US.UTF-8"), "en"),
                (Some("de_DE.UTF-8"), "de"),
                (Some("de_CH.UTF-8"), "de_CH"),
                (None, "de"),
                (None, "de_CH"),
            ] {
                run_child(
                    "backend::forms::tests::ac_632_prune_preview_formats_size_and_counts_by_locale",
                    lc_all,
                    lang,
                );
            }
            return;
        };
        let locale = locale.to_string_lossy();
        let _qt_core_app = cxx_qt_lib::QCoreApplication::new();
        cxx_kde_frameworks::ki18n::KLocalizedString::set_application_domain(
            &cxx_qt_lib::QByteArray::from("kestic"),
        );
        let summary: kestic_core::maintenance::PrunePreviewSummary = serde_json::from_str(
            r#"{"delete_packs":1234,"keep_packs":5678,"freed_summary":"to delete: 1234 packs (1.3 MiB)","transparent_command":""}"#,
        )
        .expect("valid summary");
        let text = super::prune_preview_text(Some(summary));
        assert!(
            !text.contains("MiB"),
            "(b) must not show raw restic MiB in {locale}: {text}"
        );
        match locale.as_ref() {
            "en_US.UTF-8" => {
                assert_eq!(
                    text,
                    "Data blocks to remove: 1,234\nData blocks to keep: 5,678\nSpace to free: 1.4 MB",
                    "(b) EN preview text"
                );
            }
            "de_DE.UTF-8" => {
                assert!(text.contains("1.234"), "(b) DE delete_packs: {text}");
                assert!(text.contains("5.678"), "(b) DE keep_packs: {text}");
                assert!(text.contains("1,4 MB"), "(b) DE freed size: {text}");
            }
            "de_CH.UTF-8" => {
                assert!(text.contains("1'234"), "(b) de_CH delete_packs: {text}");
                assert!(text.contains("5'678"), "(b) de_CH keep_packs: {text}");
                assert!(text.contains("1.4 MB"), "(b) de_CH freed size: {text}");
            }
            "ki18n:de" => {
                assert!(
                    text.contains("Zu entfernende Datenblöcke:")
                        && text.contains("Zu behaltende Datenblöcke:")
                        && text.contains("Frei werdender Speicher:"),
                    "(b) KI18n German labels: {text}"
                );
            }
            "ki18n:de_CH" => {
                assert!(
                    text.contains("Zu entfernende Datenblöcke:")
                        && text.contains("Zu behaltende Datenblöcke:")
                        && text.contains("Frei werdender Speicher:")
                        && !text.contains('ß'),
                    "(b) KI18n Swiss German labels: {text}"
                );
            }
            other => panic!("unexpected locale {other}"),
        }

        let small: kestic_core::maintenance::PrunePreviewSummary = serde_json::from_str(
            r#"{"delete_packs":42,"keep_packs":null,"freed_summary":"to delete: 42 packs (512 B)","transparent_command":""}"#,
        )
        .expect("small summary");
        let small_text = super::prune_preview_text(Some(small));
        assert!(
            small_text.contains("42") && small_text.contains("512 B"),
            "(b) small count and bytes: {small_text}"
        );

        let zero: kestic_core::maintenance::PrunePreviewSummary = serde_json::from_str(
            r#"{"delete_packs":0,"keep_packs":null,"freed_summary":"to delete: 0 blobs / 0 B","transparent_command":""}"#,
        )
        .expect("zero summary");
        let zero_text = super::prune_preview_text(Some(zero));
        assert!(
            zero_text.contains("0\n") && zero_text.contains("0 B"),
            "(b) zero count and bytes: {zero_text}"
        );

        let empty_text = super::prune_preview_text(Some(
            kestic_core::maintenance::PrunePreviewSummary::default(),
        ));
        assert!(
            !empty_text.is_empty(),
            "(b) empty summary text must be non-empty in {locale}"
        );
        if locale == "en_US.UTF-8" {
            assert_eq!(empty_text, "The preview reported no data to remove.");
        } else if locale == "ki18n:de" || locale == "ki18n:de_CH" {
            assert!(
                empty_text != "The preview reported no data to remove."
                    && (locale != "ki18n:de_CH" || !empty_text.contains('ß')),
                "(b) empty summary must be localized in {locale}: {empty_text}"
            );
        }

        let failed_text = super::prune_preview_text(None);
        assert!(
            !failed_text.is_empty(),
            "(b) None summary text must be non-empty in {locale}"
        );
        if locale == "en_US.UTF-8" {
            assert_eq!(
                failed_text,
                "The preview could not read the repository. It may be unreachable or locked."
            );
        } else if locale == "ki18n:de" || locale == "ki18n:de_CH" {
            assert!(
                failed_text
                    != "The preview could not read the repository. It may be unreachable or locked."
                    && (locale != "ki18n:de_CH" || !failed_text.contains('ß')),
                "(b) None summary must be localized in {locale}: {failed_text}"
            );
        }

        let overflow: kestic_core::maintenance::PrunePreviewSummary = serde_json::from_str(
            r#"{"delete_packs":4,"keep_packs":null,"freed_summary":"to delete: 4 blobs / 99999999999999999999999 TiB","transparent_command":""}"#,
        )
        .expect("overflow summary");
        let overflow_text = super::prune_preview_text(Some(overflow));
        assert!(
            overflow_text.contains(": 4")
                && !overflow_text.contains("TiB")
                && !overflow_text.contains("Space to free")
                && !overflow_text.contains("Frei werdender Speicher"),
            "(b) overflowing unreadable size must keep delete count and omit space line: {overflow_text}"
        );
    }
}
