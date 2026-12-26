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
        #[qproperty(bool, daemon_usable)]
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
        #[qproperty(QString, selected_run_destination_id)]
        #[qproperty(QString, selected_run_destination_name)]
        #[qproperty(QString, last_action_error)]
        #[qproperty(i32, active_mount_count)]
        #[qproperty(QString, active_mounts_json)]
        #[qproperty(bool, mount_busy)]
        #[qproperty(QString, mount_error_text)]
        #[qproperty(QString, mount_busy_destination_id)]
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
        #[qproperty(bool, global_paused)]
        #[qproperty(QString, global_paused_line)]
        #[qproperty(i32, default_overdue_threshold)]
        #[qproperty(i32, manual_only_hint_days)]
        #[qproperty(i32, recovery_kit_reminder_months)]
        #[qproperty(bool, notif_on_error)]
        #[qproperty(bool, notif_on_warning)]
        #[qproperty(bool, notif_on_overdue)]
        #[qproperty(bool, notif_on_maintenance_failed)]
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
        #[qproperty(QString, restore_snapshots_error_icon)]
        #[qproperty(QString, restore_snapshots_stale_marker)]
        #[qproperty(bool, restore_snapshots_stale)]
        type KesticApp = super::KesticAppRust;

        #[qsignal]
        #[cxx_name = "modelsUpdated"]
        fn models_updated(self: Pin<&mut KesticApp>);

        #[qsignal]
        #[cxx_name = "availabilityChecked"]
        fn availability_checked(self: Pin<&mut KesticApp>);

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
        #[cxx_name = "toggleWindowRequested"]
        fn toggle_window_requested(self: Pin<&mut KesticApp>);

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
        #[cxx_name = "mountOpenFolderRequested"]
        fn mount_open_folder_requested(self: Pin<&mut KesticApp>, path: QString);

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
            request_id: i32,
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
        #[cxx_name = "foundBackupsJson"]
        fn found_backups_json(self: Pin<&mut KesticApp>) -> i32;

        #[qinvokable]
        #[cxx_name = "adoptBackups"]
        fn adopt_backups(self: Pin<&mut KesticApp>, dest_id: &QString, ids_json: &QString) -> i32;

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

        /// Removes the key `dest_id` has recorded as due for removal.
        #[qinvokable]
        #[cxx_name = "removeKey"]
        fn remove_key(self: Pin<&mut KesticApp>, dest_id: &QString, key_id: &QString) -> i32;

        /// Verifies an entered recovery kit passphrase without storing it.
        #[qinvokable]
        #[cxx_name = "testRecoveryKit"]
        fn test_recovery_kit(
            self: Pin<&mut KesticApp>,
            dest_id: &QString,
            passphrase: &QString,
        ) -> i32;

        /// Snoozes the recovery kit test reminder for `dest_id` (bound to its active key ID) for 30 days.
        #[qinvokable]
        #[cxx_name = "putOffKitTestReminder"]
        fn put_off_kit_test_reminder(self: Pin<&mut Self>, dest_id: &QString);

        /// Sets the global recovery kit test reminder interval (`0`, `6`, or `12` months).
        #[qinvokable]
        #[cxx_name = "setRecoveryKitReminder"]
        fn set_recovery_kit_reminder(self: Pin<&mut KesticApp>, interval_months: i32) -> i32;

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
        #[cxx_name = "deleteSnapshots"]
        fn delete_snapshots(
            self: Pin<&mut KesticApp>,
            destination_id: &QString,
            snapshot_ids_json: &QString,
            preview_id: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "loadForeignCleanupInventory"]
        fn load_foreign_cleanup_inventory(
            self: Pin<&mut KesticApp>,
            destination_id: &QString,
        ) -> i32;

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
        #[cxx_name = "executeForeignCleanup"]
        fn execute_foreign_cleanup(
            self: Pin<&mut KesticApp>,
            destination_id: &QString,
            foreign_backup_ids_json: &QString,
            orphaned_meta_old_ids_json: &QString,
            preview_id: &QString,
        ) -> i32;

        /// Fetches the redacted diagnostic export from the daemon off the Qt thread; answers with
        /// JSON `{"suggestedFilename": "…", "suggestedFileUrl": "…", "report": "…"}` on success.
        #[qinvokable]
        #[cxx_name = "fetchDiagnostics"]
        fn fetch_diagnostics(self: Pin<&mut KesticApp>) -> i32;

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
        #[cxx_name = "applyResticSource"]
        fn apply_restic_source(
            self: Pin<&mut KesticApp>,
            kind: &QString,
            custom_path: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "cancelPendingResticSwitch"]
        fn cancel_pending_restic_switch(self: Pin<&mut KesticApp>);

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
        #[cxx_name = "forceUnmountDestination"]
        fn force_unmount_destination(self: Pin<&mut KesticApp>, destination_id: &QString);

        #[qinvokable]
        #[cxx_name = "dismissMountBusyPrompt"]
        fn dismiss_mount_busy_prompt(self: Pin<&mut KesticApp>);

        #[qinvokable]
        #[cxx_name = "clearMountFeedback"]
        fn clear_mount_feedback(self: Pin<&mut KesticApp>);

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
        #[cxx_name = "ejectDestination"]
        fn eject_destination(self: Pin<&mut KesticApp>, dest_id: &QString) -> i32;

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
        #[cxx_name = "updateBackupScheduleWithReminder"]
        fn update_backup_schedule_with_reminder(
            self: Pin<&mut KesticApp>,
            backup_id: &QString,
            schedule_json: &QString,
            overdue_threshold: i32,
            unplugged_reminder_days: i32,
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
        #[cxx_name = "scheduleFormJson"]
        fn schedule_form_json(
            self: &KesticApp,
            schedule_json: &QString,
            overdue_threshold: i32,
            form_json: &QString,
        ) -> QString;

        #[qinvokable]
        #[cxx_name = "planExcludeFolderImport"]
        fn plan_exclude_folder_import(
            self: Pin<&mut KesticApp>,
            folders_json: &QString,
            lines_text: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "applyExcludeFolderImport"]
        fn apply_exclude_folder_import(
            self: Pin<&mut KesticApp>,
            folders_json: &QString,
            lines_text: &QString,
            selected_lines_json: &QString,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "scanMissingExcludeFolders"]
        fn scan_missing_exclude_folders(
            self: Pin<&mut KesticApp>,
            backup_id: &QString,
            source_path: &QString,
            folders_json: &QString,
            lines_text: &QString,
            ignore_case: bool,
        ) -> i32;

        #[qinvokable]
        #[cxx_name = "applyMissingExcludeCleanup"]
        fn apply_missing_exclude_cleanup(
            self: Pin<&mut KesticApp>,
            backup_id: &QString,
            source_path: &QString,
            folders_json: &QString,
            lines_text: &QString,
            selected_json: &QString,
            ignore_case: bool,
        ) -> i32;
    }

    // Background threads hand the daemon's news to the object on the Qt thread.
    impl cxx_qt::Threading for KesticApp {}
}

pub(crate) mod backups;
pub(crate) mod daemon_call;
use daemon_call::Finish;
pub(crate) use daemon_call::finish_pending_calls;
pub(crate) use daemon_call::{Lane, call_daemon_on, send_to_daemon};
pub(crate) mod destinations;
pub(crate) mod diagnostics;
pub(crate) mod file_chooser;
pub(crate) mod forms;
pub(crate) mod handbook;
pub(crate) mod previews;
pub(crate) mod recovery_kit;
pub(crate) mod restic_install;
pub(crate) mod restore;
mod revisions;
pub(crate) mod schedules;
pub(crate) mod state;
use state::KesticAppRust;
pub(crate) mod system_settings;
pub(crate) mod window;

use crate::i18n::dbus_error_text;
