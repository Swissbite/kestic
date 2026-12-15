// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Primary CXX-Qt backend QObject (`KesticApp`) bridging QML pages/wizards/dialogs
//! to the Kestic daemon over `net.daester.Kestic1`.

#[cxx_qt::bridge]
pub(crate) mod qobject {
    unsafe extern "C++" {
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
    }

    extern "RustQt" {
        #[qobject]
        #[qml_element]
        #[qproperty(bool, has_config_file)]
        #[qproperty(bool, expert_mode)]
        #[qproperty(QString, daemon_version)]
        #[qproperty(QString, daemon_build_commit)]
        #[qproperty(bool, daemon_reachable)]
        #[qproperty(bool, state_loading)]
        #[qproperty(bool, restic_valid)]
        #[qproperty(QString, restic_version)]
        #[qproperty(QString, restic_binary_path)]
        #[qproperty(QString, restic_provider_kind)]
        #[qproperty(QString, restic_source_text)]
        #[qproperty(QString, restic_version_text)]
        #[qproperty(QString, restic_program_text)]
        #[qproperty(QString, restic_available_text)]
        #[qproperty(QString, restic_problem_text)]
        #[qproperty(QString, restic_problem_detail)]
        #[qproperty(bool, restic_explain_minimum)]
        #[qproperty(QString, onboarding_restic_message)]
        #[qproperty(bool, restic_offer_switch)]
        #[qproperty(bool, restic_offer_remove)]
        #[qproperty(bool, restic_app_managed_installed)]
        #[qproperty(QString, restic_action_error)]
        #[qproperty(bool, restic_offer_download)]
        #[qproperty(bool, restic_offer_update)]
        #[qproperty(bool, restic_offer_enabled)]
        #[qproperty(QString, restic_install_state)]
        #[qproperty(QString, restic_install_phase_text)]
        #[qproperty(f64, restic_install_progress)]
        #[qproperty(bool, restic_install_cancellable)]
        #[qproperty(QString, restic_install_result)]
        #[qproperty(QString, restic_install_error)]
        #[qproperty(QString, restic_install_error_detail)]
        #[qproperty(QString, blocking_kind)]
        #[qproperty(QString, blocking_message)]
        #[qproperty(QString, overall_headline)]
        #[qproperty(QString, overall_subtitle)]
        #[qproperty(QString, overall_icon)]
        #[qproperty(QString, overall_color_kind)]
        #[qproperty(bool, backups_have_attention)]
        #[qproperty(bool, destinations_have_attention)]
        #[qproperty(bool, has_unreachable_destination)]
        #[qproperty(i32, backups_count)]
        #[qproperty(QString, back_up_all_hint)]
        #[qproperty(QString, manual_run_blocked_message)]
        #[qproperty(bool, connection_test_ok)]
        #[qproperty(QString, connection_test_message)]
        #[qproperty(QString, connection_test_error_kind)]
        #[qproperty(QString, connection_test_note)]
        #[qproperty(QString, connection_test_host_key)]
        #[qproperty(QString, connection_test_detected_mode)]
        #[qproperty(QString, selected_run_id)]
        #[qproperty(QString, selected_run_title)]
        #[qproperty(QString, selected_run_status_line)]
        #[qproperty(QString, selected_run_subtitle)]
        #[qproperty(QString, selected_run_status_icon)]
        #[qproperty(QString, selected_run_status_color)]
        #[qproperty(QString, selected_run_result_summary)]
        #[qproperty(QString, selected_run_error_summary)]
        #[qproperty(QString, selected_run_error_kind)]
        #[qproperty(QString, selected_run_error_action)]
        #[qproperty(QString, selected_run_error_raw)]
        #[qproperty(QString, selected_run_unreadable_json)]
        #[qproperty(QString, selected_run_clean_up_json)]
        #[qproperty(QString, selected_run_commands_json)]
        #[qproperty(QString, selected_run_transparent_command)]
        #[qproperty(QString, selected_run_log_path)]
        #[qproperty(QString, selected_run_backup_id)]
        #[qproperty(QString, last_action_error)]
        #[qproperty(i32, active_mount_count)]
        #[qproperty(QString, active_mounts_json)]
        #[qproperty(bool, mount_busy)]
        #[qproperty(QString, mount_error_text)]
        #[qproperty(bool, mount_just_succeeded)]
        #[qproperty(bool, show_about_on_start)]
        #[qproperty(bool, show_restore_on_start)]
        #[qproperty(QString, show_run_on_start)]
        #[qproperty(bool, show_run_fix_on_start)]
        #[qproperty(QString, show_backup_on_start)]
        #[qproperty(bool, quit_has_running_run)]
        #[qproperty(QString, quit_running_backup_name)]
        #[qproperty(QString, dry_run_error)]
        #[qproperty(QString, dry_run_error_kind)]
        #[qproperty(QString, retention_preview_error)]
        #[qproperty(QString, retention_preview_error_kind)]
        #[qproperty(QString, delete_preview_error)]
        #[qproperty(QString, delete_preview_error_kind)]
        #[qproperty(QString, foreign_cleanup_preview_error)]
        #[qproperty(QString, foreign_cleanup_preview_error_kind)]
        #[qproperty(bool, global_paused)]
        #[qproperty(QString, global_paused_line)]
        #[qproperty(i32, default_overdue_threshold)]
        #[qproperty(i32, manual_only_hint_days)]
        #[qproperty(bool, notif_on_error)]
        #[qproperty(bool, notif_on_warning)]
        #[qproperty(bool, notif_on_overdue)]
        #[qproperty(bool, notif_on_maintenance_failed)]
        #[qproperty(bool, notif_on_restic_update)]
        #[qproperty(QString, start_all_skipped_message)]
        #[qproperty(QString, condition_override_backup_id)]
        #[qproperty(QString, condition_override_backup_name)]
        #[qproperty(QString, condition_override_message)]
        #[qproperty(bool, maintenance_preview_loading)]
        #[qproperty(bool, restore_overview_loading)]
        #[qproperty(bool, restore_snapshots_loading)]
        #[qproperty(QString, restore_snapshots_backup_id)]
        #[qproperty(QString, restore_snapshots_error)]
        #[qproperty(QString, restore_snapshots_error_kind)]
        type KesticApp = super::KesticAppRust;

        #[qsignal]
        #[cxx_name = "modelsUpdated"]
        fn models_updated(self: Pin<&mut KesticApp>);

        /// The daemon answered the call `request` that an invokable started: `ok` and, where the
        /// call has one, its result (JSON or an id).
        #[qsignal]
        #[cxx_name = "daemonCallDone"]
        fn daemon_call_done(self: Pin<&mut KesticApp>, request: i32, ok: bool, result: QString);

        #[qsignal]
        #[cxx_name = "restoreOverviewUpdated"]
        fn restore_overview_updated(self: Pin<&mut KesticApp>);

        #[qsignal]
        #[cxx_name = "restoreSnapshotsUpdated"]
        fn restore_snapshots_updated(self: Pin<&mut KesticApp>);

        #[qsignal]
        #[cxx_name = "passiveNotification"]
        fn passive_notification(self: Pin<&mut KesticApp>, message: QString);

        /// Text for a screen reader; `assertive` interrupts what it reads.
        #[qsignal]
        #[cxx_name = "announcementRequested"]
        fn announcement_requested(self: Pin<&mut KesticApp>, message: QString, assertive: bool);

        #[qsignal]
        #[cxx_name = "showWindowRequested"]
        fn show_window_requested(self: Pin<&mut KesticApp>);

        #[qsignal]
        #[cxx_name = "aboutRequested"]
        fn about_requested(self: Pin<&mut KesticApp>);

        #[qsignal]
        #[cxx_name = "restoreTabRequested"]
        fn restore_tab_requested(self: Pin<&mut KesticApp>);

        /// A notification button asks for the run detail; `fix` also runs its recovery action.
        #[qsignal]
        #[cxx_name = "runDetailRequested"]
        fn run_detail_requested(self: Pin<&mut KesticApp>, run_id: QString, fix: bool);

        #[qsignal]
        #[cxx_name = "backupDetailRequested"]
        fn backup_detail_requested(self: Pin<&mut KesticApp>, backup_id: QString);

        #[qsignal]
        #[cxx_name = "quitConfirmationRequested"]
        fn quit_confirmation_requested(
            self: Pin<&mut KesticApp>,
            has_running_run: bool,
            running_backup_name: QString,
        );

        #[qsignal]
        #[cxx_name = "conditionOverrideRequested"]
        fn condition_override_requested(
            self: Pin<&mut KesticApp>,
            backup_id: QString,
            backup_name: QString,
            message: QString,
        );

        #[qsignal]
        #[cxx_name = "maintenancePreviewReady"]
        fn maintenance_preview_ready(
            self: Pin<&mut KesticApp>,
            dest_id: QString,
            summary_json: QString,
            error_message: QString,
        );

        #[qsignal]
        #[cxx_name = "foreignCleanupInventoryReady"]
        fn foreign_cleanup_inventory_ready(
            self: Pin<&mut KesticApp>,
            dest_id: QString,
            inventory_json: QString,
            error_message: QString,
        );

        #[qsignal]
        #[cxx_name = "connectionTestRetried"]
        fn connection_test_retried(self: Pin<&mut KesticApp>, ok: bool);

        #[qsignal]
        #[cxx_name = "kitActivationRetried"]
        fn kit_activation_retried(
            self: Pin<&mut KesticApp>,
            dest_id: QString,
            outcome: QString,
            detail: QString,
        );

        #[qsignal]
        #[cxx_name = "keyRemovalRetried"]
        fn key_removal_retried(
            self: Pin<&mut KesticApp>,
            dest_id: QString,
            ok: bool,
            error: QString,
        );

        #[qsignal]
        #[cxx_name = "backupSnapshotPreviewUpdated"]
        fn backup_snapshot_preview_updated(self: Pin<&mut KesticApp>, backup_id: QString);

        #[qinvokable]
        fn initialize(self: Pin<&mut KesticApp>);

        #[qinvokable]
        #[cxx_name = "retryStartDaemon"]
        fn retry_start_daemon(self: Pin<&mut KesticApp>);

        #[qinvokable]
        #[cxx_name = "unlockSecretStore"]
        fn unlock_secret_store(self: Pin<&mut KesticApp>);

        #[qinvokable]
        #[cxx_name = "windowActive"]
        fn window_active(self: Pin<&mut KesticApp>, active: bool, page: &QString);

        #[qinvokable]
        #[cxx_name = "windowClosed"]
        fn window_closed(self: Pin<&mut KesticApp>);

        #[qinvokable]
        #[cxx_name = "checkAvailability"]
        fn check_availability(self: Pin<&mut KesticApp>, force: bool);

        #[qinvokable]
        #[cxx_name = "startBackup"]
        fn start_backup(self: Pin<&mut KesticApp>, backup_id: &QString);

        #[qinvokable]
        #[cxx_name = "startAllBackups"]
        fn start_all_backups(self: Pin<&mut KesticApp>);

        #[qinvokable]
        #[cxx_name = "cancelRun"]
        fn cancel_run(self: Pin<&mut KesticApp>, run_id: &QString);

        #[qinvokable]
        #[cxx_name = "dismissManualRunBlocked"]
        fn dismiss_manual_run_blocked(self: Pin<&mut KesticApp>);

        #[qinvokable]
        #[cxx_name = "destinationTypeCardsJson"]
        fn destination_type_cards_json(self: Pin<&mut KesticApp>) -> i32;

        #[qinvokable]
        #[cxx_name = "removableDrivesJson"]
        fn removable_drives_json(self: Pin<&mut KesticApp>) -> i32;

        #[qinvokable]
        #[cxx_name = "adoptableBackupsJson"]
        fn adoptable_backups_json(self: Pin<&mut KesticApp>, dest_id: &QString) -> i32;

        #[qinvokable]
        #[cxx_name = "repositorySummaryJson"]
        fn repository_summary_json(self: Pin<&mut KesticApp>, dest_id: &QString) -> i32;

        #[qinvokable]
        #[cxx_name = "destinationIdsKey"]
        fn destination_ids_key(self: &KesticApp) -> QString;

        #[qinvokable]
        #[cxx_name = "foundBackupsJson"]
        fn found_backups_json(self: Pin<&mut KesticApp>) -> i32;

        #[qinvokable]
        #[cxx_name = "adoptBackups"]
        fn adopt_backups(self: Pin<&mut KesticApp>, dest_id: &QString, ids_json: &QString) -> i32;

        #[qinvokable]
        #[cxx_name = "adoptConfirmText"]
        fn adopt_confirm_text(self: &KesticApp, snapshot_count: i32) -> QString;

        #[qinvokable]
        #[cxx_name = "adoptionProgressJson"]
        fn adoption_progress_json(self: &KesticApp, dest_id: &QString, run_id: &QString)
        -> QString;

        #[qinvokable]
        #[cxx_name = "localFolderFromUrl"]
        fn local_folder_from_url(self: &KesticApp, url: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "folderDialogStart"]
        fn folder_dialog_start(self: &KesticApp, current: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "genericFieldsErrors"]
        fn generic_fields_errors(self: &KesticApp, url: &QString, env_json: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "restUrlError"]
        fn rest_url_error(self: &KesticApp, url: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "envVarSecretByDefault"]
        fn env_var_secret_by_default(self: &KesticApp, name: &QString) -> bool;

        #[qinvokable]
        #[cxx_name = "destinationFieldChecks"]
        fn destination_field_checks(self: &KesticApp, fields_json: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "testDestination"]
        fn test_destination(
            self: Pin<&mut KesticApp>,
            fields_json: &QString,
            mode: &QString,
            repo_pw: &QString,
            backend_secrets_json: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "addDestination"]
        fn add_destination(
            self: Pin<&mut KesticApp>,
            fields_json: &QString,
            mode: &QString,
            repo_pw: &QString,
            backend_secrets_json: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "connectDestination"]
        fn connect_destination(
            self: Pin<&mut KesticApp>,
            fields_json: &QString,
            repo_pw: &QString,
            backend_secrets_json: &QString,
            as_recovery_passphrase: bool,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "removeOldDailyKey"]
        fn remove_old_daily_key(
            self: Pin<&mut KesticApp>,
            dest_id: &QString,
            key_id: &QString,
            removal_token: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "dismissOldDailyKeyOffer"]
        fn dismiss_old_daily_key_offer(self: Pin<&mut KesticApp>, removal_token: &QString) -> i32;

        #[qinvokable]
        #[cxx_name = "updateDestination"]
        fn update_destination(
            self: Pin<&mut KesticApp>,
            id: &QString,
            fields_json: &QString,
            mode: &QString,
            repo_pw: &QString,
            backend_secrets_json: &QString,
            verify_connection: bool,
        ) -> i32;

        /// The revision of the backup in the window's state; an editor page keeps it from its
        /// opening and sends it when it saves.
        #[qinvokable]
        #[cxx_name = "backupRevision"]
        fn backup_revision(self: &KesticApp, backup_id: &QString) -> QString;

        /// The revision of the destination in the window's state.
        #[qinvokable]
        #[cxx_name = "destinationRevision"]
        fn destination_revision(self: &KesticApp, dest_id: &QString) -> QString;

        /// A new recovery passphrase; empty when the random generator failed.
        #[qinvokable]
        #[cxx_name = "newRecoveryPassphrase"]
        fn new_recovery_passphrase(self: Pin<&mut KesticApp>) -> QString;

        /// The kit text for the destination of the form fields and `passphrase`.
        #[qinvokable]
        #[cxx_name = "recoveryKitText"]
        fn recovery_kit_text(
            self: &KesticApp,
            fields_json: &QString,
            passphrase: &QString,
        ) -> QString;

        /// The kit text for the saved destination `dest_id` and `passphrase`.
        #[qinvokable]
        #[cxx_name = "destinationKitText"]
        fn destination_kit_text(
            self: &KesticApp,
            dest_id: &QString,
            passphrase: &QString,
        ) -> QString;

        /// Saves the kit text to a new private file, checking against every backup source and the
        /// chosen source; returns JSON `{"status": "saved" | "saved_in_source" | "error", "message": "…"}`.
        #[qinvokable]
        #[cxx_name = "saveRecoveryKitFile"]
        fn save_recovery_kit_file(
            self: &KesticApp,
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
            self: &KesticApp,
            mount_point: &QString,
            drive_name: &QString,
            text: &QString,
            chosen_source: &QString,
        ) -> QString;

        /// Activates the confirmed kit in place of the kit `replaces_key_id` (empty for a first
        /// kit); the request answers `active`, `active_old_kit_kept`, `not_active` or
        /// `possibly_not_active`. When `allow_retry` is true and the password store is locked,
        /// unlocking retries activation with the same passphrase.
        #[qinvokable]
        #[cxx_name = "activateRecoveryKit"]
        fn activate_recovery_kit(
            self: Pin<&mut KesticApp>,
            dest_id: &QString,
            passphrase: &QString,
            replaces_key_id: &QString,
            allow_retry: bool,
        ) -> i32;

        /// Discards a queued recovery-kit retry once its page has left the result view.
        #[qinvokable]
        #[cxx_name = "clearBlockedKitAction"]
        fn clear_blocked_kit_action(self: &KesticApp);

        /// Removes the key `dest_id` has recorded as due for removal.
        #[qinvokable]
        #[cxx_name = "removeKey"]
        fn remove_key(self: Pin<&mut KesticApp>, dest_id: &QString, key_id: &QString) -> i32;

        /// The kit of `dest_id` for the kit page, as JSON.
        #[qinvokable]
        #[cxx_name = "recoveryKitStatus"]
        fn recovery_kit_status(self: &KesticApp, dest_id: &QString) -> QString;

        /// Destinations without a recovery kit for the overview hint, as JSON.
        #[qinvokable]
        #[cxx_name = "missingKits"]
        fn missing_kits(self: &KesticApp) -> QString;

        /// Hides the overview kit hint of `dest_id` for a while («Later»).
        #[qinvokable]
        #[cxx_name = "putOffKitHint"]
        fn put_off_kit_hint(self: &KesticApp, dest_id: &QString);

        #[qinvokable]
        #[cxx_name = "updateDestinationPassword"]
        fn update_destination_password(
            self: Pin<&mut KesticApp>,
            dest_id: &QString,
            new_pw: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "changeRepositoryPassword"]
        fn change_repository_password(
            self: Pin<&mut KesticApp>,
            dest_id: &QString,
            new_pw: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "trustHostKey"]
        fn trust_host_key(self: Pin<&mut KesticApp>, host_key_id: &QString) -> i32;

        #[qinvokable]
        #[cxx_name = "replaceHostKey"]
        fn replace_host_key(self: Pin<&mut KesticApp>, host_key_id: &QString) -> i32;

        #[qinvokable]
        #[cxx_name = "removeDestination"]
        fn remove_destination(self: Pin<&mut KesticApp>, dest_id: &QString) -> i32;

        #[qinvokable]
        #[cxx_name = "addBackup"]
        fn add_backup(
            self: Pin<&mut KesticApp>,
            name: &QString,
            source_path: &QString,
            dest_id: &QString,
            excludes_text: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "onboardingDefaultExcludesJson"]
        fn onboarding_default_excludes_json(self: &KesticApp) -> QString;

        #[qinvokable]
        #[cxx_name = "onboardingNextBackupText"]
        fn onboarding_next_backup_text(self: &KesticApp, backup_id: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "addBackupWithExcludes"]
        fn add_backup_with_excludes(
            self: Pin<&mut KesticApp>,
            name: &QString,
            source_path: &QString,
            dest_id: &QString,
            excludes_json: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "updateBackupExcludes"]
        fn update_backup_excludes(
            self: Pin<&mut KesticApp>,
            backup_id: &QString,
            excludes_json: &QString,
            revision: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "updateBackupRetention"]
        fn update_backup_retention(
            self: Pin<&mut KesticApp>,
            backup_id: &QString,
            retention_json: &QString,
            revision: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "updateBackupSource"]
        fn update_backup_source(
            self: Pin<&mut KesticApp>,
            backup_id: &QString,
            source_path: &QString,
            revision: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "renameBackup"]
        fn rename_backup(self: Pin<&mut KesticApp>, backup_id: &QString, new_name: &QString)
        -> i32;

        #[qinvokable]
        #[cxx_name = "reassignBackup"]
        fn reassign_backup(
            self: Pin<&mut KesticApp>,
            backup_id: &QString,
            new_dest_id: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "removeBackup"]
        fn remove_backup(self: Pin<&mut KesticApp>, backup_id: &QString) -> i32;

        #[qinvokable]
        #[cxx_name = "addExcludePathToBackup"]
        fn add_exclude_path_to_backup(
            self: Pin<&mut KesticApp>,
            backup_id: &QString,
            path: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "formatBytes"]
        fn format_bytes(self: &KesticApp, bytes: i64) -> QString;

        #[qinvokable]
        #[cxx_name = "formatExcludeRuleForItem"]
        fn format_exclude_rule_for_item(self: Pin<&mut KesticApp>, item_path: &QString) -> i32;

        #[qinvokable]
        #[cxx_name = "lintExcludes"]
        fn lint_excludes(self: Pin<&mut KesticApp>, excludes_json: &QString) -> i32;

        #[qinvokable]
        #[cxx_name = "testExcludePath"]
        fn test_exclude_path(
            self: Pin<&mut KesticApp>,
            backup_id: &QString,
            excludes_json: &QString,
            test_path: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "normalizeExcludeFolder"]
        fn normalize_exclude_folder(self: &KesticApp, folder_path: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "openExcludeFolderPicker"]
        fn open_exclude_folder_picker(
            self: Pin<&mut KesticApp>,
            source_path: &QString,
            existing_json: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "listExcludeSubfolders"]
        fn list_exclude_subfolders(
            self: Pin<&mut KesticApp>,
            root: &QString,
            dir: &QString,
            existing_json: &QString,
            pending_json: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "togglePendingExcludeRule"]
        fn toggle_pending_exclude_rule(
            self: &KesticApp,
            pending_json: &QString,
            rule: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "closeExcludeFolderPicker"]
        fn close_exclude_folder_picker(self: &KesticApp);

        #[qinvokable]
        #[cxx_name = "mergeExcludeFolders"]
        fn merge_exclude_folders(
            self: &KesticApp,
            existing_json: &QString,
            candidates_json: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "hasExcludedDescendant"]
        fn has_excluded_descendant(
            self: &KesticApp,
            existing_json: &QString,
            pending_json: &QString,
            rule: &QString,
        ) -> bool;

        #[qinvokable]
        #[cxx_name = "startBackupDryRun"]
        fn start_backup_dry_run(
            self: Pin<&mut KesticApp>,
            backup_id: &QString,
            excludes_json: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "startDraftBackupDryRun"]
        fn start_draft_backup_dry_run(
            self: Pin<&mut KesticApp>,
            source_path: &QString,
            excludes_json: &QString,
            destination_local_path: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "pollBackupDryRun"]
        fn poll_backup_dry_run(self: Pin<&mut KesticApp>, preview_id: &QString) -> i32;

        #[qinvokable]
        #[cxx_name = "cancelBackupDryRun"]
        fn cancel_backup_dry_run(self: Pin<&mut KesticApp>, preview_id: &QString);

        #[qinvokable]
        #[cxx_name = "retentionPresetJson"]
        fn retention_preset_json(self: &KesticApp, preset_name: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "startRetentionPreview"]
        fn start_retention_preview(
            self: Pin<&mut KesticApp>,
            backup_id: &QString,
            retention_json: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "pollRetentionPreview"]
        fn poll_retention_preview(self: Pin<&mut KesticApp>, preview_id: &QString) -> i32;

        #[qinvokable]
        #[cxx_name = "cancelRetentionPreview"]
        fn cancel_retention_preview(self: Pin<&mut KesticApp>, preview_id: &QString);

        #[qinvokable]
        #[cxx_name = "startDeleteSnapshotsPreview"]
        fn start_delete_snapshots_preview(
            self: Pin<&mut KesticApp>,
            destination_id: &QString,
            snapshot_ids_json: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "pollDeleteSnapshotsPreview"]
        fn poll_delete_snapshots_preview(self: Pin<&mut KesticApp>, preview_id: &QString) -> i32;

        #[qinvokable]
        #[cxx_name = "cancelDeleteSnapshotsPreview"]
        fn cancel_delete_snapshots_preview(self: Pin<&mut KesticApp>, preview_id: &QString);

        #[qinvokable]
        #[cxx_name = "deleteSnapshots"]
        fn delete_snapshots(
            self: Pin<&mut KesticApp>,
            destination_id: &QString,
            snapshot_ids_json: &QString,
            preview_id: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "loadForeignCleanupInventory"]
        fn load_foreign_cleanup_inventory(self: Pin<&mut KesticApp>, destination_id: &QString);

        #[qinvokable]
        #[cxx_name = "startForeignCleanupPreview"]
        fn start_foreign_cleanup_preview(
            self: Pin<&mut KesticApp>,
            destination_id: &QString,
            foreign_backup_ids_json: &QString,
            orphaned_meta_old_ids_json: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "pollForeignCleanupPreview"]
        fn poll_foreign_cleanup_preview(self: Pin<&mut KesticApp>, preview_id: &QString) -> i32;

        #[qinvokable]
        #[cxx_name = "cancelForeignCleanupPreview"]
        fn cancel_foreign_cleanup_preview(self: Pin<&mut KesticApp>, preview_id: &QString);

        #[qinvokable]
        #[cxx_name = "executeForeignCleanup"]
        fn execute_foreign_cleanup(
            self: Pin<&mut KesticApp>,
            destination_id: &QString,
            foreign_backup_ids_json: &QString,
            orphaned_meta_old_ids_json: &QString,
            preview_id: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "isRunFinished"]
        fn is_run_finished(self: &KesticApp, run_id: &QString) -> bool;

        #[qinvokable]
        #[cxx_name = "forgetDaemonCall"]
        fn forget_daemon_call(self: &KesticApp, request: i32);

        /// Default filename (`kestic-diagnostics-<YYYY-MM-DD>.txt`) from `SystemClock`.
        #[qinvokable]
        #[cxx_name = "suggestedDiagnosticFilename"]
        fn suggested_diagnostic_filename(self: &KesticApp) -> QString;

        /// Fetches the redacted diagnostic export from the daemon off the Qt thread; answers with
        /// JSON `{"suggestedFilename": "…", "suggestedFileUrl": "…", "report": "…"}` on success.
        #[qinvokable]
        #[cxx_name = "fetchDiagnostics"]
        fn fetch_diagnostics(self: Pin<&mut KesticApp>) -> i32;

        /// Writes `report` to the local file selected by `url` with `0600` permissions and
        /// `create_new`; returns JSON `{"status": "saved" | "error", "message": "…", "path": "…"}`.
        #[qinvokable]
        #[cxx_name = "saveDiagnosticFile"]
        fn save_diagnostic_file(self: &KesticApp, url: &QString, report: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "detectSource"]
        fn detect_source(self: Pin<&mut KesticApp>, path: &QString) -> i32;

        #[qinvokable]
        #[cxx_name = "mountsBelowSource"]
        fn mounts_below_source(
            self: Pin<&mut KesticApp>,
            source_path: &QString,
            one_file_system: bool,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "addExcludeFolderToBackup"]
        fn add_exclude_folder_to_backup(
            self: Pin<&mut KesticApp>,
            backup_id: &QString,
            folder_rule: &QString,
            revision: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "checkNestedSources"]
        fn check_nested_sources(
            self: Pin<&mut KesticApp>,
            candidate_id: &QString,
            candidate_path: &QString,
            destination_id: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "runDestinationMaintenance"]
        fn run_destination_maintenance(self: Pin<&mut KesticApp>, destination_id: &QString);

        #[qinvokable]
        #[cxx_name = "loadRunDetail"]
        fn load_run_detail(self: Pin<&mut KesticApp>, run_id: &QString) -> i32;

        #[qinvokable]
        #[cxx_name = "runStatusIcon"]
        fn run_status_icon(self: &KesticApp, run_id: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "getBackupTransparentCommand"]
        fn get_backup_transparent_command(self: &KesticApp, backup_id: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "getCommandText"]
        fn get_command_text(
            self: &KesticApp,
            kind: &QString,
            backup_id: &QString,
            destination_id: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "getWizardCommandText"]
        fn get_wizard_command_text(
            self: &KesticApp,
            kinds: &QString,
            destination_id: &QString,
            fields_json: &QString,
            backup_draft_json: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "getRestoreCommandText"]
        fn get_restore_command_text(
            self: &KesticApp,
            destination_id: &QString,
            overwrite_mode: &QString,
            preview_required: bool,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "getShellEnvironment"]
        fn get_shell_environment(self: &KesticApp, destination_id: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "getRetentionCommandText"]
        fn get_retention_command_text(
            self: &KesticApp,
            backup_id: &QString,
            retention_json: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "loadRestoreOverview"]
        fn load_restore_overview(self: Pin<&mut KesticApp>);

        #[qinvokable]
        #[cxx_name = "clearRestoreOverviewCache"]
        fn clear_restore_overview_cache(self: Pin<&mut KesticApp>);

        #[qinvokable]
        #[cxx_name = "loadRestoreSnapshots"]
        fn load_restore_snapshots(self: Pin<&mut KesticApp>, backup_id: &QString);

        #[qinvokable]
        #[cxx_name = "loadBackupSnapshotPreview"]
        fn load_backup_snapshot_preview(self: Pin<&mut KesticApp>, backup_id: &QString);

        #[qinvokable]
        #[cxx_name = "refreshBackupSnapshotPreviewIfChanged"]
        fn refresh_backup_snapshot_preview_if_changed(
            self: Pin<&mut KesticApp>,
            backup_id: &QString,
        );

        #[qinvokable]
        #[cxx_name = "backupSnapshotPreviewJson"]
        fn backup_snapshot_preview_json(self: &KesticApp, backup_id: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "resticMinimumVersion"]
        fn restic_minimum_version(self: &KesticApp) -> QString;

        #[qinvokable]
        #[cxx_name = "applyResticSource"]
        fn apply_restic_source(
            self: Pin<&mut KesticApp>,
            kind: &QString,
            custom_path: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "switchResticToAutomatic"]
        fn switch_restic_to_automatic(self: Pin<&mut KesticApp>);

        #[qinvokable]
        #[cxx_name = "removeAppManagedRestic"]
        fn remove_app_managed_restic(self: Pin<&mut KesticApp>);

        #[qinvokable]
        #[cxx_name = "startResticInstall"]
        fn start_restic_install(self: Pin<&mut KesticApp>);

        #[qinvokable]
        #[cxx_name = "pollResticInstall"]
        fn poll_restic_install(self: Pin<&mut KesticApp>);

        #[qinvokable]
        #[cxx_name = "cancelResticInstall"]
        fn cancel_restic_install(self: Pin<&mut KesticApp>);

        #[qinvokable]
        #[cxx_name = "updateExpertMode"]
        fn update_expert_mode(self: Pin<&mut KesticApp>, enabled: bool) -> i32;

        #[qinvokable]
        #[cxx_name = "copyToClipboard"]
        fn copy_to_clipboard(self: &KesticApp, text: &QString);

        #[qinvokable]
        #[cxx_name = "confirmQuit"]
        fn confirm_quit(self: Pin<&mut KesticApp>) -> i32;

        #[qinvokable]
        #[cxx_name = "mountDestination"]
        fn mount_destination(
            self: Pin<&mut KesticApp>,
            destination_id: &QString,
            snapshot_id: &QString,
        );

        #[qinvokable]
        #[cxx_name = "unmountDestination"]
        fn unmount_destination(self: Pin<&mut KesticApp>, destination_id: &QString);

        #[qinvokable]
        #[cxx_name = "clearMountFeedback"]
        fn clear_mount_feedback(self: Pin<&mut KesticApp>);

        #[qinvokable]
        #[cxx_name = "homeDir"]
        fn home_dir(self: &KesticApp) -> QString;

        #[qinvokable]
        #[cxx_name = "shortenHomePath"]
        fn shorten_home_path(self: &KesticApp, path: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "buildBackupConfigTomlSnippet"]
        fn build_backup_config_toml_snippet(self: &KesticApp, backup_id: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "recoveryActionLabel"]
        fn recovery_action_label(self: &KesticApp, action_code: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "openHandbook"]
        fn open_handbook(self: &KesticApp) -> QString;

        #[qinvokable]
        #[cxx_name = "openHelpForErrorKind"]
        fn open_help_for_error_kind(self: &KesticApp, error_kind: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "openHelpForConnectionTest"]
        fn open_help_for_connection_test(self: &KesticApp, code: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "connectionTestHasHelp"]
        fn connection_test_has_help(self: &KesticApp, code: &QString) -> bool;

        #[qinvokable]
        #[cxx_name = "hasOpenModalPopup"]
        fn has_open_modal_popup(self: &KesticApp) -> bool;

        #[qinvokable]
        #[cxx_name = "clearConnectionTestError"]
        fn clear_connection_test_error(self: Pin<&mut KesticApp>);

        #[qinvokable]
        #[cxx_name = "pauseGlobal"]
        fn pause_global(self: Pin<&mut KesticApp>, duration_kind: &QString);

        #[qinvokable]
        #[cxx_name = "resumeGlobal"]
        fn resume_global(self: Pin<&mut KesticApp>);

        #[qinvokable]
        #[cxx_name = "pauseBackup"]
        fn pause_backup(self: Pin<&mut KesticApp>, backup_id: &QString, duration_kind: &QString);

        #[qinvokable]
        #[cxx_name = "resumeBackup"]
        fn resume_backup(self: Pin<&mut KesticApp>, backup_id: &QString);

        #[qinvokable]
        #[cxx_name = "startBackupOverride"]
        fn start_backup_override(self: Pin<&mut KesticApp>, backup_id: &QString);

        #[qinvokable]
        #[cxx_name = "dismissStartAllSkipped"]
        fn dismiss_start_all_skipped(self: Pin<&mut KesticApp>);

        #[qinvokable]
        #[cxx_name = "unlockDestination"]
        fn unlock_destination(self: Pin<&mut KesticApp>, dest_id: &QString) -> i32;

        #[qinvokable]
        #[cxx_name = "previewDestinationMaintenance"]
        fn preview_destination_maintenance(self: Pin<&mut KesticApp>, dest_id: &QString);

        #[qinvokable]
        #[cxx_name = "updateDestinationMaintenance"]
        fn update_destination_maintenance(
            self: Pin<&mut KesticApp>,
            dest_id: &QString,
            maintenance_json: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "updateDestinationUntaggedRetention"]
        fn update_destination_untagged_retention(
            self: Pin<&mut KesticApp>,
            dest_id: &QString,
            config_json: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "updateBackupSchedule"]
        fn update_backup_schedule(
            self: Pin<&mut KesticApp>,
            backup_id: &QString,
            schedule_json: &QString,
            overdue_threshold: i32,
            revision: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "updateBackupConditions"]
        fn update_backup_conditions(
            self: Pin<&mut KesticApp>,
            backup_id: &QString,
            conditions_json: &QString,
            revision: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "updateSettings"]
        fn update_settings(
            self: Pin<&mut KesticApp>,
            default_overdue_threshold: i32,
            manual_only_hint_days: i32,
            on_error: bool,
            on_warning: bool,
            on_overdue: bool,
            on_maintenance_failed: bool,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "listKnownNetworksJson"]
        fn list_known_networks_json(self: Pin<&mut KesticApp>) -> i32;

        #[qinvokable]
        #[cxx_name = "todayIsoDate"]
        fn today_iso_date(self: &KesticApp) -> QString;

        #[qinvokable]
        #[cxx_name = "validateScheduleJson"]
        fn validate_schedule_json(self: &KesticApp, schedule_json: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "previewScheduleSlotsJson"]
        fn preview_schedule_slots_json(self: &KesticApp, schedule_json: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "formatMaintenanceSummaryJson"]
        fn format_maintenance_summary_json(self: &KesticApp, maintenance_json: &QString)
        -> QString;

        #[qinvokable]
        #[cxx_name = "passwordProblem"]
        fn password_problem(self: &KesticApp, password: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "retentionFormJson"]
        fn retention_form_json(self: &KesticApp, policy_json: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "retentionTimelineExample"]
        fn retention_timeline_example(
            self: &KesticApp,
            policy_json: &QString,
            schedule_json: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "retentionTimelinePreview"]
        fn retention_timeline_preview(
            self: &KesticApp,
            snapshots_json: &QString,
            policy_json: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "retentionFormState"]
        fn retention_form_state(
            self: &KesticApp,
            form_json: &QString,
            saved_json: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "hourlyRuleMeetsSlowerSchedule"]
        fn hourly_rule_meets_slower_schedule(
            self: &KesticApp,
            policy_json: &QString,
            schedule_json: &QString,
        ) -> bool;

        #[qinvokable]
        #[cxx_name = "scheduleFormJson"]
        fn schedule_form_json(
            self: &KesticApp,
            schedule_json: &QString,
            overdue_threshold: i32,
            form_json: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "scheduleFormState"]
        fn schedule_form_state(
            self: &KesticApp,
            form_json: &QString,
            saved_json: &QString,
            saved_overdue_threshold: i32,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "excludeFormJson"]
        fn exclude_form_json(self: &KesticApp, excludes_json: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "excludeFormState"]
        fn exclude_form_state(
            self: &KesticApp,
            form_json: &QString,
            saved_json: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "autoExcludeForBackup"]
        fn auto_exclude_for_backup(self: &KesticApp, backup_id: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "sourceRepositoriesInPath"]
        fn source_repositories_in_path(
            self: &KesticApp,
            backup_id: &QString,
            source_path: &QString,
            own_destination_id: &QString,
            excludes_json: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "excludeLintFix"]
        fn exclude_lint_fix(
            self: &KesticApp,
            lines_text: &QString,
            parent_rule: &QString,
            suggested_fix: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "maintenanceFormJson"]
        fn maintenance_form_json(self: &KesticApp, maintenance_json: &QString) -> QString;

        #[qinvokable]
        #[cxx_name = "maintenanceFormState"]
        fn maintenance_form_state(
            self: &KesticApp,
            form_json: &QString,
            saved_json: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "maintenancePreviewText"]
        fn maintenance_preview_text(self: &KesticApp, summary_json: &QString) -> QString;

        /// The geometry the main window starts with on the Qt platform `platform`, as JSON
        /// (`width`, `height` and, where the window may place itself, `x`, `y`).
        #[qinvokable]
        #[cxx_name = "startupWindowGeometry"]
        fn startup_window_geometry(
            self: &KesticApp,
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
            self: &KesticApp,
            platform: &QString,
            width: i32,
            height: i32,
            x: i32,
            y: i32,
        ) -> bool;

        /// Whether a program that opens System Settings modules is installed.
        #[qinvokable]
        #[cxx_name = "systemSettingsAvailable"]
        fn system_settings_available(self: &KesticApp) -> bool;

        /// Opens the System Settings module `module` (`kcm_autostart` or `kcm_notifications`);
        /// false when it could not be started.
        #[qinvokable]
        #[cxx_name = "openSystemSettings"]
        fn open_system_settings(self: &KesticApp, module: &QString) -> bool;
    }

    // Background threads hand the daemon's news to the object on the Qt thread.
    impl cxx_qt::Threading for KesticApp {}
}

mod backups;
mod daemon_call;
pub(crate) use daemon_call::finish_pending_calls;
pub(crate) use daemon_call::{Lane, call_daemon_on, send_to_daemon};
mod destinations;
mod diagnostics;
mod file_chooser;
mod forms;
mod handbook;
mod previews;
mod restic_install;
pub(crate) mod restore;
mod revisions;
mod schedules;
mod state;
mod system_settings;
mod window;

use crate::i18n::not_found_text;
use crate::overview::announcements::RunAnnouncer;
use crate::settings::restic_section_view::PendingSwitch;
use crate::state_cache::{lookup_backup_summary, shared_state};
use cxx_qt_lib::QString;
use kestic_core::model::Backup;
use kestic_core::sync::LockUnpoisoned;
use kestic_daemon::dbus_api::KesticDbusError;
use serde::de::DeserializeOwned;
use std::pin::Pin;

#[derive(Default)]
pub struct KesticAppRust {
    /// Runs of each backup in the last state, to announce what changed.
    run_announcer: RunAnnouncer,
    has_config_file: bool,
    expert_mode: bool,
    daemon_version: QString,
    daemon_build_commit: QString,
    daemon_reachable: bool,
    state_loading: bool,
    restic_valid: bool,
    restic_version: QString,
    restic_binary_path: QString,
    restic_provider_kind: QString,
    restic_source_text: QString,
    restic_version_text: QString,
    restic_program_text: QString,
    restic_available_text: QString,
    restic_problem_text: QString,
    restic_problem_detail: QString,
    restic_explain_minimum: bool,
    onboarding_restic_message: QString,
    restic_offer_switch: bool,
    restic_offer_remove: bool,
    restic_uses_app_managed: bool,
    restic_app_managed_installed: bool,
    /// Why the last switch or removal in the restic section failed.
    restic_action_error: QString,
    restic_offer_download: bool,
    restic_offer_update: bool,
    restic_offer_enabled: bool,
    /// `""` before the first installation of this session, else the state of the last one.
    restic_install_state: QString,
    restic_install_phase_text: QString,
    restic_install_progress: f64,
    restic_install_cancellable: bool,
    restic_install_result: QString,
    restic_install_error: QString,
    restic_install_error_detail: QString,
    /// `install_id` of the last installation started from this GUI.
    restic_install_id: String,
    /// The switch to «Managed by Kestic» that waits for the installation the source dialog
    /// started.
    restic_switch_after_install: PendingSwitch,
    /// An installation was asked for and its id has not arrived yet.
    restic_install_starting: bool,
    /// A status of the installation was asked for and has not arrived yet.
    restic_install_polling: bool,
    blocking_kind: QString,
    blocking_message: QString,
    overall_headline: QString,
    overall_subtitle: QString,
    overall_icon: QString,
    overall_color_kind: QString,
    backups_have_attention: bool,
    destinations_have_attention: bool,
    has_unreachable_destination: bool,
    backups_count: i32,
    back_up_all_hint: QString,
    manual_run_blocked_message: QString,
    connection_test_ok: bool,
    connection_test_message: QString,
    connection_test_error_kind: QString,
    connection_test_note: QString,
    /// `HostKeyDto` as JSON when the last connection test reported `unknown_host_key`, else
    /// empty.
    connection_test_host_key: QString,
    connection_test_detected_mode: QString,
    selected_run_id: QString,
    selected_run_title: QString,
    selected_run_status_line: QString,
    selected_run_subtitle: QString,
    selected_run_status_icon: QString,
    selected_run_status_color: QString,
    selected_run_result_summary: QString,
    selected_run_error_summary: QString,
    selected_run_error_kind: QString,
    selected_run_error_action: QString,
    selected_run_error_raw: QString,
    selected_run_unreadable_json: QString,
    /// Rows of the clean-up table of a maintenance run (`prune --json`), as JSON.
    selected_run_clean_up_json: QString,
    selected_run_commands_json: QString,
    selected_run_transparent_command: QString,
    selected_run_log_path: QString,
    selected_run_backup_id: QString,
    last_action_error: QString,
    active_mount_count: i32,
    active_mounts_json: QString,
    mount_busy: bool,
    mount_error_text: QString,
    mount_just_succeeded: bool,
    show_about_on_start: bool,
    show_restore_on_start: bool,
    show_run_on_start: QString,
    show_run_fix_on_start: bool,
    show_backup_on_start: QString,
    quit_has_running_run: bool,
    quit_running_backup_name: QString,
    dry_run_error: QString,
    dry_run_error_kind: QString,
    retention_preview_error: QString,
    retention_preview_error_kind: QString,
    delete_preview_error: QString,
    delete_preview_error_kind: QString,
    foreign_cleanup_preview_error: QString,
    foreign_cleanup_preview_error_kind: QString,
    global_paused: bool,
    global_paused_line: QString,
    default_overdue_threshold: i32,
    manual_only_hint_days: i32,
    notif_on_error: bool,
    notif_on_warning: bool,
    notif_on_overdue: bool,
    notif_on_maintenance_failed: bool,
    notif_on_restic_update: bool,
    start_all_skipped_message: QString,
    condition_override_backup_id: QString,
    condition_override_backup_name: QString,
    condition_override_message: QString,
    maintenance_preview_loading: bool,
    restore_overview_loading: bool,
    restore_snapshots_loading: bool,
    restore_snapshots_backup_id: QString,
    restore_snapshots_error: QString,
    restore_snapshots_error_kind: QString,
}

use crate::i18n::dbus_error_text;

/// What a finished daemon call from QML does besides refreshing the state.
#[derive(Clone, Copy, PartialEq)]
enum Finish {
    /// Only clear or show the error line.
    Plain,
    /// A failure is also shown as a passive notification.
    NotifyOnError,
}

impl qobject::KesticApp {
    /// Shows `text` in the action error line.
    fn show_action_error(mut self: Pin<&mut Self>, text: &str) {
        self.as_mut().set_last_action_error(QString::from(text));
    }

    /// The value of `result`; otherwise shows the error text and returns `None`.
    fn ok_or_show<T, E: ToString>(mut self: Pin<&mut Self>, result: Result<T, E>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(err) => {
                self.as_mut().show_action_error(&err.to_string());
                None
            }
        }
    }

    /// Like [`Self::ok_or_show`] for a failed daemon call.
    fn ok_or_show_dbus<T, E>(mut self: Pin<&mut Self>, result: Result<T, E>) -> Option<T>
    where
        E: Clone + Into<KesticDbusError>,
    {
        match result {
            Ok(value) => Some(value),
            Err(err) => {
                self.as_mut().show_action_error(&dbus_error_text(&err));
                None
            }
        }
    }

    /// The configured backup `backup_id`; shows "not found" if there is none.
    fn existing_backup_or_err(mut self: Pin<&mut Self>, backup_id: &str) -> Option<Backup> {
        let existing = {
            let guard = shared_state().lock_unpoisoned();
            guard
                .state
                .as_ref()
                .and_then(|s| lookup_backup_summary(s, backup_id))
                .map(|b| b.backup.clone())
        };
        if existing.is_none() {
            self.as_mut().show_action_error(&not_found_text());
        }
        existing
    }

    /// Parses `json` from QML; shows the parse error if it is malformed.
    fn parse_json_or_err<T: DeserializeOwned>(
        mut self: Pin<&mut Self>,
        json: &QString,
    ) -> Option<T> {
        match serde_json::from_str(&json.to_string()) {
            Ok(value) => Some(value),
            Err(err) => {
                self.as_mut().show_action_error(&err.to_string());
                None
            }
        }
    }
}
