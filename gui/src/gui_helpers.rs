// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! `GuiHelpers` QML singleton: form, formatting, window, handbook, validation, and cache-backed helpers.

#[cxx_qt::bridge]
mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qml_singleton]
        type GuiHelpers = super::GuiHelpersRust;
    }

    extern "RustQt" {
        #[qinvokable]
        #[cxx_name = "destinationIdsKey"]
        fn destination_ids_key(self: &GuiHelpers) -> QString;

        #[qinvokable]
        #[cxx_name = "adoptConfirmText"]
        fn adopt_confirm_text(self: &GuiHelpers, snapshot_count: i32) -> QString;

        #[qinvokable]
        #[cxx_name = "adoptionProgressJson"]
        fn adoption_progress_json(
            self: &GuiHelpers,
            dest_id: &QString,
            run_id: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "localFolderFromUrl"]
        fn local_folder_from_url(self: &GuiHelpers, url: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "folderDialogStart"]
        fn folder_dialog_start(self: &GuiHelpers, current: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "genericFieldsErrors"]
        fn generic_fields_errors(self: &GuiHelpers, url: &QString, env_json: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "restUrlError"]
        fn rest_url_error(self: &GuiHelpers, url: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "envVarSecretByDefault"]
        fn env_var_secret_by_default(self: &GuiHelpers, name: &QString) -> bool;

        #[qinvokable]
        #[cxx_name = "destinationFieldChecks"]
        fn destination_field_checks(self: &GuiHelpers, fields_json: &QString) -> QString;

        /// The kit text for the destination of the form fields and `passphrase`.
        #[qinvokable]
        #[cxx_name = "recoveryKitText"]
        fn recovery_kit_text(
            self: &GuiHelpers,
            fields_json: &QString,
            passphrase: &QString,
        ) -> QString;

        /// The kit text for the saved destination `dest_id` and `passphrase`.
        #[qinvokable]
        #[cxx_name = "destinationKitText"]
        fn destination_kit_text(
            self: &GuiHelpers,
            dest_id: &QString,
            passphrase: &QString,
        ) -> QString;

        /// Saves the kit text to a new private file, checking against every backup source and the
        /// chosen source; returns JSON `{"status": "saved" | "saved_in_source" | "error", "message": "…"}`.
        #[qinvokable]
        #[cxx_name = "saveRecoveryKitFile"]
        fn save_recovery_kit_file(
            self: &GuiHelpers,
            url: &QString,
            text: &QString,
            chosen_source: &QString,
        ) -> QString;

        /// Saves the kit text to `kestic-recovery-kit.txt` on the mounted removable drive
        /// `mount_point` with read-back verification; returns JSON
        /// `{"status": "saved" | "saved_in_source" | "error", "message": "…", "path": "…"}`.
        #[qinvokable]
        #[cxx_name = "saveRecoveryKitToDrive"]
        fn save_recovery_kit_to_drive(
            self: &GuiHelpers,
            mount_point: &QString,
            drive_name: &QString,
            text: &QString,
            chosen_source: &QString,
        ) -> QString;

        /// Discards a queued recovery-kit retry once its page has left the result view.
        #[qinvokable]
        #[cxx_name = "clearBlockedKitAction"]
        fn clear_blocked_kit_action(self: &GuiHelpers);

        /// The kit of `dest_id` for the kit page, as JSON.
        #[qinvokable]
        #[cxx_name = "recoveryKitStatus"]
        fn recovery_kit_status(self: &GuiHelpers, dest_id: &QString) -> QString;

        /// Destinations without a recovery kit for the overview hint, as JSON.
        #[qinvokable]
        #[cxx_name = "missingKits"]
        fn missing_kits(self: &GuiHelpers) -> QString;

        /// Hides the overview kit hint of `dest_id` for a while («Later»).
        #[qinvokable]
        #[cxx_name = "putOffKitHint"]
        fn put_off_kit_hint(self: &GuiHelpers, dest_id: &QString);

        /// Destinations whose recovery kit test reminder is due and not snoozed, as JSON.
        #[qinvokable]
        #[cxx_name = "kitTestReminders"]
        fn kit_test_reminders(self: &GuiHelpers) -> QString;

        #[qinvokable]
        #[cxx_name = "onboardingDefaultExcludesJson"]
        fn onboarding_default_excludes_json(self: &GuiHelpers) -> QString;

        #[qinvokable]
        #[cxx_name = "onboardingNextBackupText"]
        fn onboarding_next_backup_text(self: &GuiHelpers, backup_id: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "formatBytes"]
        fn format_bytes(self: &GuiHelpers, bytes: f64) -> QString;

        #[qinvokable]
        #[cxx_name = "formatCount"]
        fn format_count(self: &GuiHelpers, count: f64) -> QString;

        #[qinvokable]
        #[cxx_name = "togglePendingExcludeRule"]
        fn toggle_pending_exclude_rule(
            self: &GuiHelpers,
            pending_json: &QString,
            rule: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "closeExcludeFolderPicker"]
        fn close_exclude_folder_picker(self: &GuiHelpers);

        #[qinvokable]
        #[cxx_name = "mergeExcludeFolders"]
        fn merge_exclude_folders(
            self: &GuiHelpers,
            existing_json: &QString,
            candidates_json: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "hasExcludedDescendant"]
        fn has_excluded_descendant(
            self: &GuiHelpers,
            existing_json: &QString,
            pending_json: &QString,
            rule: &QString,
        ) -> bool;

        #[qinvokable]
        #[cxx_name = "retentionPresetJson"]
        fn retention_preset_json(self: &GuiHelpers, preset_name: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "cancelDeleteSnapshotsPreview"]
        fn cancel_delete_snapshots_preview(self: &GuiHelpers, preview_id: &QString);

        #[qinvokable]
        #[cxx_name = "cancelForeignCleanupPreview"]
        fn cancel_foreign_cleanup_preview(self: &GuiHelpers, preview_id: &QString);

        #[qinvokable]
        #[cxx_name = "isRunFinished"]
        fn is_run_finished(self: &GuiHelpers, run_id: &QString) -> bool;

        #[qinvokable]
        #[cxx_name = "forgetDaemonCall"]
        fn forget_daemon_call(self: &GuiHelpers, request: i32);

        /// Default filename (`kestic-diagnostics-<YYYY-MM-DD>.txt`) from `SystemClock`.
        #[qinvokable]
        #[cxx_name = "suggestedDiagnosticFilename"]
        fn suggested_diagnostic_filename(self: &GuiHelpers) -> QString;

        /// Writes `report` to the local file selected by `url` with `0600` permissions and
        /// `create_new`; returns JSON `{"status": "saved" | "error", "message": "…", "path": "…"}`.
        #[qinvokable]
        #[cxx_name = "saveDiagnosticFile"]
        fn save_diagnostic_file(self: &GuiHelpers, url: &QString, report: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "runStatusIcon"]
        fn run_status_icon(self: &GuiHelpers, run_id: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "getWizardCommandText"]
        fn get_wizard_command_text(
            self: &GuiHelpers,
            kinds: &QString,
            destination_id: &QString,
            fields_json: &QString,
            backup_draft_json: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "getRestoreCommandText"]
        fn get_restore_command_text(
            self: &GuiHelpers,
            destination_id: &QString,
            overwrite_mode: &QString,
            preview_required: bool,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "getShellEnvironment"]
        fn get_shell_environment(self: &GuiHelpers, destination_id: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "getRetentionCommandText"]
        fn get_retention_command_text(
            self: &GuiHelpers,
            backup_id: &QString,
            retention_json: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "backupSnapshotPreviewJson"]
        fn backup_snapshot_preview_json(self: &GuiHelpers, backup_id: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "backupKnownToHaveNoSnapshots"]
        fn backup_known_to_have_no_snapshots(self: &GuiHelpers, backup_id: &QString) -> bool;

        #[qinvokable]
        #[cxx_name = "resticMinimumVersion"]
        fn restic_minimum_version(self: &GuiHelpers) -> QString;

        #[qinvokable]
        #[cxx_name = "copyToClipboard"]
        fn copy_to_clipboard(self: &GuiHelpers, text: &QString);

        #[qinvokable]
        #[cxx_name = "homeDir"]
        fn home_dir(self: &GuiHelpers) -> QString;

        #[qinvokable]
        #[cxx_name = "shortenHomePath"]
        fn shorten_home_path(self: &GuiHelpers, path: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "buildBackupConfigTomlSnippet"]
        fn build_backup_config_toml_snippet(self: &GuiHelpers, backup_id: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "recoveryActionLabel"]
        fn recovery_action_label(self: &GuiHelpers, action_code: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "openHandbook"]
        fn open_handbook(self: &GuiHelpers) -> QString;

        #[qinvokable]
        #[cxx_name = "openHelpForErrorKind"]
        fn open_help_for_error_kind(self: &GuiHelpers, error_kind: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "openHelpForConnectionTest"]
        fn open_help_for_connection_test(self: &GuiHelpers, code: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "connectionTestHasHelp"]
        fn connection_test_has_help(self: &GuiHelpers, code: &QString) -> bool;

        #[qinvokable]
        #[cxx_name = "hasOpenModalPopup"]
        fn has_open_modal_popup(self: &GuiHelpers) -> bool;

        #[qinvokable]
        #[cxx_name = "todayIsoDate"]
        fn today_iso_date(self: &GuiHelpers) -> QString;

        #[qinvokable]
        #[cxx_name = "validateScheduleJson"]
        fn validate_schedule_json(self: &GuiHelpers, schedule_json: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "previewScheduleSlotsJson"]
        fn preview_schedule_slots_json(self: &GuiHelpers, schedule_json: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "formatMaintenanceSummaryJson"]
        fn format_maintenance_summary_json(
            self: &GuiHelpers,
            maintenance_json: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "passwordProblem"]
        fn password_problem(self: &GuiHelpers, password: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "retentionFormJson"]
        fn retention_form_json(self: &GuiHelpers, policy_json: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "retentionTimelineExample"]
        fn retention_timeline_example(
            self: &GuiHelpers,
            policy_json: &QString,
            schedule_json: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "retentionTimelinePreview"]
        fn retention_timeline_preview(
            self: &GuiHelpers,
            snapshots_json: &QString,
            policy_json: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "retentionFormState"]
        fn retention_form_state(
            self: &GuiHelpers,
            form_json: &QString,
            saved_json: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "hourlyRuleMeetsSlowerSchedule"]
        fn hourly_rule_meets_slower_schedule(
            self: &GuiHelpers,
            policy_json: &QString,
            schedule_json: &QString,
        ) -> bool;

        #[qinvokable]
        #[cxx_name = "scheduleFormState"]
        fn schedule_form_state(
            self: &GuiHelpers,
            form_json: &QString,
            saved_json: &QString,
            saved_overdue_threshold: i32,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "excludeFormJson"]
        fn exclude_form_json(self: &GuiHelpers, excludes_json: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "excludeFormState"]
        fn exclude_form_state(
            self: &GuiHelpers,
            form_json: &QString,
            saved_json: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "autoExcludeForBackup"]
        fn auto_exclude_for_backup(self: &GuiHelpers, backup_id: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "sourceRepositoriesInPath"]
        fn source_repositories_in_path(
            self: &GuiHelpers,
            backup_id: &QString,
            source_path: &QString,
            own_destination_id: &QString,
            excludes_json: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "excludeLintFix"]
        fn exclude_lint_fix(
            self: &GuiHelpers,
            lines_text: &QString,
            warning_json: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "maintenanceFormJson"]
        fn maintenance_form_json(self: &GuiHelpers, maintenance_json: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "maintenanceFormState"]
        fn maintenance_form_state(
            self: &GuiHelpers,
            form_json: &QString,
            saved_json: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "untaggedRetentionFormJson"]
        fn untagged_retention_form_json(self: &GuiHelpers, saved_json: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "untaggedRetentionFormState"]
        fn untagged_retention_form_state(
            self: &GuiHelpers,
            form_json: &QString,
            saved_json: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "runConditionsFormJson"]
        fn run_conditions_form_json(self: &GuiHelpers, saved_json: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "runConditionsFormState"]
        fn run_conditions_form_state(
            self: &GuiHelpers,
            form_json: &QString,
            saved_json: &QString,
            network_destination: bool,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "maintenancePreviewText"]
        fn maintenance_preview_text(self: &GuiHelpers, summary_json: &QString) -> QString;

        /// The geometry the main window starts with on the Qt platform `platform`, as JSON
        /// (`width`, `height` and, where the window may place itself, `x`, `y`).
        #[qinvokable]
        #[cxx_name = "startupWindowGeometry"]
        fn startup_window_geometry(
            self: &GuiHelpers,
            platform: &QString,
            minimum_width: i32,
            minimum_height: i32,
            default_width: i32,
            default_height: i32,
        ) -> QString;

        /// Keeps the current geometry of the main window for the next start.
        #[qinvokable]
        #[cxx_name = "saveWindowGeometry"]
        fn save_window_geometry(
            self: &GuiHelpers,
            platform: &QString,
            width: i32,
            height: i32,
            x: i32,
            y: i32,
        ) -> bool;

        /// Whether a program that opens System Settings modules is installed.
        #[qinvokable]
        #[cxx_name = "systemSettingsAvailable"]
        fn system_settings_available(self: &GuiHelpers) -> bool;

        /// Opens the System Settings module `module` (`kcm_autostart` or `kcm_notifications`);
        /// false when it could not be started.
        #[qinvokable]
        #[cxx_name = "openSystemSettings"]
        fn open_system_settings(self: &GuiHelpers, module: &QString) -> bool;

        #[qinvokable]
        #[cxx_name = "commandLinesForWrap"]
        fn command_lines_for_wrap(self: &GuiHelpers, text: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "elideActionParam"]
        fn elide_action_param(self: &GuiHelpers, raw: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "lineNumbersText"]
        fn line_numbers_text(self: &GuiHelpers, line_count: i32) -> QString;

        #[qinvokable]
        #[cxx_name = "removeExcludeFolderAt"]
        fn remove_exclude_folder_at(
            self: &GuiHelpers,
            folders_json: &QString,
            index: i32,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "excludeUncheckedOptionsText"]
        fn exclude_unchecked_options_text(self: &GuiHelpers, keys_json: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "excludeTestPathResultText"]
        fn exclude_test_path_result_text(self: &GuiHelpers, result_json: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "toggleScheduleWeekday"]
        fn toggle_schedule_weekday(
            self: &GuiHelpers,
            weekdays_json: &QString,
            key: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "scheduleFrequencyIndex"]
        fn schedule_frequency_index(self: &GuiHelpers, kind: &QString) -> i32;

        #[qinvokable]
        #[cxx_name = "tabNameForIndex"]
        fn tab_name_for_index(self: &GuiHelpers, idx: i32) -> QString;

        #[qinvokable]
        #[cxx_name = "isListDetailTab"]
        fn is_list_detail_tab(self: &GuiHelpers, tab: i32) -> bool;

    }
}

use cxx_qt::CxxQtType;
use cxx_qt_lib::QString;

#[derive(Default)]
pub struct GuiHelpersRust;

impl qobject::GuiHelpers {
    fn destination_ids_key(&self) -> QString {
        self.rust().destination_ids_key()
    }

    fn adopt_confirm_text(&self, snapshot_count: i32) -> QString {
        self.rust().adopt_confirm_text(snapshot_count)
    }

    fn adoption_progress_json(&self, dest_id: &QString, run_id: &QString) -> QString {
        self.rust().adoption_progress_json(dest_id, run_id)
    }

    fn local_folder_from_url(&self, url: &QString) -> QString {
        self.rust().local_folder_from_url(url)
    }

    fn folder_dialog_start(&self, current: &QString) -> QString {
        self.rust().folder_dialog_start(current)
    }

    fn generic_fields_errors(&self, url: &QString, env_json: &QString) -> QString {
        self.rust().generic_fields_errors(url, env_json)
    }

    fn rest_url_error(&self, url: &QString) -> QString {
        self.rust().rest_url_error(url)
    }

    fn env_var_secret_by_default(&self, name: &QString) -> bool {
        self.rust().env_var_secret_by_default(name)
    }

    fn destination_field_checks(&self, fields_json: &QString) -> QString {
        self.rust().destination_field_checks(fields_json)
    }

    fn recovery_kit_text(&self, fields_json: &QString, passphrase: &QString) -> QString {
        self.rust().recovery_kit_text(fields_json, passphrase)
    }

    fn destination_kit_text(&self, dest_id: &QString, passphrase: &QString) -> QString {
        self.rust().destination_kit_text(dest_id, passphrase)
    }

    fn save_recovery_kit_file(
        &self,
        url: &QString,
        text: &QString,
        chosen_source: &QString,
    ) -> QString {
        self.rust().save_recovery_kit_file(url, text, chosen_source)
    }

    fn save_recovery_kit_to_drive(
        &self,
        mount_point: &QString,
        drive_name: &QString,
        text: &QString,
        chosen_source: &QString,
    ) -> QString {
        self.rust()
            .save_recovery_kit_to_drive(mount_point, drive_name, text, chosen_source)
    }

    fn clear_blocked_kit_action(&self) {
        self.rust().clear_blocked_kit_action();
    }

    fn recovery_kit_status(&self, dest_id: &QString) -> QString {
        self.rust().recovery_kit_status(dest_id)
    }

    fn missing_kits(&self) -> QString {
        self.rust().missing_kits()
    }

    fn put_off_kit_hint(&self, dest_id: &QString) {
        self.rust().put_off_kit_hint(dest_id);
    }

    fn kit_test_reminders(&self) -> QString {
        self.rust().kit_test_reminders()
    }

    fn onboarding_default_excludes_json(&self) -> QString {
        self.rust().onboarding_default_excludes_json()
    }

    fn onboarding_next_backup_text(&self, backup_id: &QString) -> QString {
        self.rust().onboarding_next_backup_text(backup_id)
    }

    fn format_bytes(&self, bytes: f64) -> QString {
        self.rust().format_bytes(bytes)
    }

    fn format_count(&self, count: f64) -> QString {
        self.rust().format_count(count)
    }

    fn toggle_pending_exclude_rule(&self, pending_json: &QString, rule: &QString) -> QString {
        self.rust().toggle_pending_exclude_rule(pending_json, rule)
    }

    fn close_exclude_folder_picker(&self) {
        self.rust().close_exclude_folder_picker();
    }

    fn merge_exclude_folders(&self, existing_json: &QString, candidates_json: &QString) -> QString {
        self.rust()
            .merge_exclude_folders(existing_json, candidates_json)
    }

    fn has_excluded_descendant(
        &self,
        existing_json: &QString,
        pending_json: &QString,
        rule: &QString,
    ) -> bool {
        self.rust()
            .has_excluded_descendant(existing_json, pending_json, rule)
    }

    fn retention_preset_json(&self, preset_name: &QString) -> QString {
        self.rust().retention_preset_json(preset_name)
    }

    fn cancel_delete_snapshots_preview(&self, preview_id: &QString) {
        self.rust().cancel_delete_snapshots_preview(preview_id);
    }

    fn cancel_foreign_cleanup_preview(&self, preview_id: &QString) {
        self.rust().cancel_foreign_cleanup_preview(preview_id);
    }

    fn is_run_finished(&self, run_id: &QString) -> bool {
        self.rust().is_run_finished(run_id)
    }

    fn forget_daemon_call(&self, request: i32) {
        self.rust().forget_daemon_call(request);
    }

    fn suggested_diagnostic_filename(&self) -> QString {
        self.rust().suggested_diagnostic_filename()
    }

    fn save_diagnostic_file(&self, url: &QString, report: &QString) -> QString {
        self.rust().save_diagnostic_file(url, report)
    }

    fn run_status_icon(&self, run_id: &QString) -> QString {
        self.rust().run_status_icon(run_id)
    }

    fn get_wizard_command_text(
        &self,
        kinds: &QString,
        destination_id: &QString,
        fields_json: &QString,
        backup_draft_json: &QString,
    ) -> QString {
        self.rust()
            .get_wizard_command_text(kinds, destination_id, fields_json, backup_draft_json)
    }

    fn get_restore_command_text(
        &self,
        destination_id: &QString,
        overwrite_mode: &QString,
        preview_required: bool,
    ) -> QString {
        self.rust()
            .get_restore_command_text(destination_id, overwrite_mode, preview_required)
    }

    fn get_shell_environment(&self, destination_id: &QString) -> QString {
        self.rust().get_shell_environment(destination_id)
    }

    fn get_retention_command_text(&self, backup_id: &QString, retention_json: &QString) -> QString {
        self.rust()
            .get_retention_command_text(backup_id, retention_json)
    }

    fn backup_snapshot_preview_json(&self, backup_id: &QString) -> QString {
        self.rust().backup_snapshot_preview_json(backup_id)
    }

    fn backup_known_to_have_no_snapshots(&self, backup_id: &QString) -> bool {
        self.rust().backup_known_to_have_no_snapshots(backup_id)
    }

    fn restic_minimum_version(&self) -> QString {
        self.rust().restic_minimum_version()
    }

    fn copy_to_clipboard(&self, text: &QString) {
        self.rust().copy_to_clipboard(text);
    }

    fn home_dir(&self) -> QString {
        self.rust().home_dir()
    }

    fn shorten_home_path(&self, path: &QString) -> QString {
        self.rust().shorten_home_path(path)
    }

    fn build_backup_config_toml_snippet(&self, backup_id: &QString) -> QString {
        self.rust().build_backup_config_toml_snippet(backup_id)
    }

    fn recovery_action_label(&self, action_code: &QString) -> QString {
        self.rust().recovery_action_label(action_code)
    }

    fn open_handbook(&self) -> QString {
        self.rust().open_handbook()
    }

    fn open_help_for_error_kind(&self, error_kind: &QString) -> QString {
        self.rust().open_help_for_error_kind(error_kind)
    }

    fn open_help_for_connection_test(&self, code: &QString) -> QString {
        self.rust().open_help_for_connection_test(code)
    }

    fn connection_test_has_help(&self, code: &QString) -> bool {
        self.rust().connection_test_has_help(code)
    }

    fn has_open_modal_popup(&self) -> bool {
        self.rust().has_open_modal_popup()
    }

    fn today_iso_date(&self) -> QString {
        self.rust().today_iso_date()
    }

    fn validate_schedule_json(&self, schedule_json: &QString) -> QString {
        self.rust().validate_schedule_json(schedule_json)
    }

    fn preview_schedule_slots_json(&self, schedule_json: &QString) -> QString {
        self.rust().preview_schedule_slots_json(schedule_json)
    }

    fn format_maintenance_summary_json(&self, maintenance_json: &QString) -> QString {
        self.rust()
            .format_maintenance_summary_json(maintenance_json)
    }

    fn password_problem(&self, password: &QString) -> QString {
        self.rust().password_problem(password)
    }

    fn retention_form_json(&self, policy_json: &QString) -> QString {
        self.rust().retention_form_json(policy_json)
    }

    fn retention_timeline_example(
        &self,
        policy_json: &QString,
        schedule_json: &QString,
    ) -> QString {
        self.rust()
            .retention_timeline_example(policy_json, schedule_json)
    }

    fn retention_timeline_preview(
        &self,
        snapshots_json: &QString,
        policy_json: &QString,
    ) -> QString {
        self.rust()
            .retention_timeline_preview(snapshots_json, policy_json)
    }

    fn retention_form_state(&self, form_json: &QString, saved_json: &QString) -> QString {
        self.rust().retention_form_state(form_json, saved_json)
    }

    fn hourly_rule_meets_slower_schedule(
        &self,
        policy_json: &QString,
        schedule_json: &QString,
    ) -> bool {
        self.rust()
            .hourly_rule_meets_slower_schedule(policy_json, schedule_json)
    }

    fn schedule_form_state(
        &self,
        form_json: &QString,
        saved_json: &QString,
        saved_overdue_threshold: i32,
    ) -> QString {
        self.rust()
            .schedule_form_state(form_json, saved_json, saved_overdue_threshold)
    }

    fn exclude_form_json(&self, excludes_json: &QString) -> QString {
        self.rust().exclude_form_json(excludes_json)
    }

    fn exclude_form_state(&self, form_json: &QString, saved_json: &QString) -> QString {
        self.rust().exclude_form_state(form_json, saved_json)
    }

    fn auto_exclude_for_backup(&self, backup_id: &QString) -> QString {
        self.rust().auto_exclude_for_backup(backup_id)
    }

    fn source_repositories_in_path(
        &self,
        backup_id: &QString,
        source_path: &QString,
        own_destination_id: &QString,
        excludes_json: &QString,
    ) -> QString {
        self.rust().source_repositories_in_path(
            backup_id,
            source_path,
            own_destination_id,
            excludes_json,
        )
    }

    fn exclude_lint_fix(&self, lines_text: &QString, warning_json: &QString) -> QString {
        self.rust().exclude_lint_fix(lines_text, warning_json)
    }

    fn maintenance_form_json(&self, maintenance_json: &QString) -> QString {
        self.rust().maintenance_form_json(maintenance_json)
    }

    fn maintenance_form_state(&self, form_json: &QString, saved_json: &QString) -> QString {
        self.rust().maintenance_form_state(form_json, saved_json)
    }

    fn untagged_retention_form_json(&self, saved_json: &QString) -> QString {
        self.rust().untagged_retention_form_json(saved_json)
    }

    fn untagged_retention_form_state(&self, form_json: &QString, saved_json: &QString) -> QString {
        self.rust()
            .untagged_retention_form_state(form_json, saved_json)
    }

    fn run_conditions_form_json(&self, saved_json: &QString) -> QString {
        self.rust().run_conditions_form_json(saved_json)
    }

    fn run_conditions_form_state(
        &self,
        form_json: &QString,
        saved_json: &QString,
        network_destination: bool,
    ) -> QString {
        self.rust()
            .run_conditions_form_state(form_json, saved_json, network_destination)
    }

    fn maintenance_preview_text(&self, summary_json: &QString) -> QString {
        self.rust().maintenance_preview_text(summary_json)
    }

    fn startup_window_geometry(
        &self,
        platform: &QString,
        minimum_width: i32,
        minimum_height: i32,
        default_width: i32,
        default_height: i32,
    ) -> QString {
        self.rust().startup_window_geometry(
            platform,
            minimum_width,
            minimum_height,
            default_width,
            default_height,
        )
    }

    fn save_window_geometry(
        &self,
        platform: &QString,
        width: i32,
        height: i32,
        x: i32,
        y: i32,
    ) -> bool {
        self.rust()
            .save_window_geometry(platform, width, height, x, y)
    }

    fn system_settings_available(&self) -> bool {
        self.rust().system_settings_available()
    }

    fn open_system_settings(&self, module: &QString) -> bool {
        self.rust().open_system_settings(module)
    }

    fn command_lines_for_wrap(&self, text: &QString) -> QString {
        self.rust().command_lines_for_wrap(text)
    }

    fn elide_action_param(&self, raw: &QString) -> QString {
        self.rust().elide_action_param(raw)
    }

    fn line_numbers_text(&self, line_count: i32) -> QString {
        self.rust().line_numbers_text(line_count)
    }

    fn remove_exclude_folder_at(&self, folders_json: &QString, index: i32) -> QString {
        self.rust().remove_exclude_folder_at(folders_json, index)
    }

    fn exclude_unchecked_options_text(&self, keys_json: &QString) -> QString {
        self.rust().exclude_unchecked_options_text(keys_json)
    }

    fn exclude_test_path_result_text(&self, result_json: &QString) -> QString {
        self.rust().exclude_test_path_result_text(result_json)
    }

    fn toggle_schedule_weekday(&self, weekdays_json: &QString, key: &QString) -> QString {
        self.rust().toggle_schedule_weekday(weekdays_json, key)
    }

    fn schedule_frequency_index(&self, kind: &QString) -> i32 {
        self.rust().schedule_frequency_index(kind)
    }

    fn tab_name_for_index(&self, idx: i32) -> QString {
        self.rust().tab_name_for_index(idx)
    }

    fn is_list_detail_tab(&self, tab: i32) -> bool {
        self.rust().is_list_detail_tab(tab)
    }
}
