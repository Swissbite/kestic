// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! D-Bus server (`net.daester.Kestic1`) and asynchronous signal emitters for the Kestic daemon.

mod signals;

use signals::DestinationForm;
pub(crate) use signals::{
    close_after_pending_replies, emit_manual_run_blocked, emit_quit_confirmation_requested,
    emit_run_progress, emit_run_updated, emit_show_about_requested, emit_show_backup_requested,
    emit_show_restore_requested, emit_show_run_requested, emit_show_window_requested,
    emit_status_changed, emit_status_changed_async, emit_toggle_window_requested,
};

use crate::dbus_api::{KesticDbusError, to_json_arg};
use crate::service::{
    DaemonCore, KitRequest, activate_recovery_kit_unlocked, add_exclude_rule_for_item_unlocked,
    adopt_backups_async, build_diagnostic_report_unlocked, change_repository_password_unlocked,
    connect_destination_unlocked, delete_snapshots_async, detect_source_unlocked,
    dismiss_old_daily_key_offer_unlocked, drain_queued_backups_async,
    execute_foreign_cleanup_async, get_foreign_cleanup_inventory_unlocked, get_run_detail_unlocked,
    list_adoptable_backups_unlocked, list_backup_snapshots_unlocked,
    list_destination_snapshots_unlocked, mounts_below_source_unlocked,
    preview_destination_maintenance_unlocked, refresh_availability_unlocked,
    remove_app_managed_restic, remove_destination_unlocked, remove_key_unlocked,
    remove_old_daily_key_unlocked, replace_host_key_unlocked, repository_summary_unlocked,
    run_destination_maintenance_async, set_restic_provider_unlocked, start_all_backups_async,
    start_backup_async, start_backup_dry_run_async, start_backup_override_async,
    start_delete_snapshots_preview_async, start_draft_backup_dry_run_async,
    start_foreign_cleanup_preview_async, start_restic_install_async, start_restore_async,
    start_retention_preview_async, start_snapshot_query_async,
    trigger_background_availability_probe, trust_host_key_unlocked, unlock_destination_async,
    update_destination_password_unlocked, window_closed,
};
use crate::single_instance::{InstanceAcquire, SingleInstanceLock};

use kestic_core::keys::secret_text::SecretText;
use kestic_core::sync::LockUnpoisoned;
use std::sync::{Arc, Mutex};
use zbus::interface;
use zbus::object_server::SignalEmitter;

pub(super) struct KesticDbusV1Service {
    pub(super) core: Arc<Mutex<DaemonCore>>,
}

#[interface(name = "net.daester.Kestic1")]
impl KesticDbusV1Service {
    #[zbus(name = "DaemonVersion")]
    fn daemon_version(&self) -> String {
        crate::daemon_version().to_string()
    }

    #[zbus(name = "GetState")]
    fn get_state(&self) -> Result<String, KesticDbusError> {
        super::service::reap_dead_mounts(&self.core);
        to_json_arg(&self.core.lock_unpoisoned().build_state_and_tray().0)
    }

    #[zbus(name = "GetRunDetail")]
    async fn get_run_detail(&self, run_id: &str) -> Result<String, KesticDbusError> {
        let id = run_id.to_string();
        self.blocking_json(move |core| get_run_detail_unlocked(core, &id))
            .await
    }

    #[zbus(name = "ExportDiagnostics")]
    async fn export_diagnostics(
        &self,
        gui_version: &str,
        gui_build_commit: &str,
    ) -> Result<String, KesticDbusError> {
        let (ver, commit) = (gui_version.to_string(), gui_build_commit.to_string());
        self.blocking_json(move |core| build_diagnostic_report_unlocked(core, &ver, &commit))
            .await
    }

    #[zbus(name = "ListBackupSnapshots")]
    async fn list_backup_snapshots(&self, backup_id: &str) -> Result<String, KesticDbusError> {
        let id = backup_id.to_string();
        self.blocking_json(move |core| list_backup_snapshots_unlocked(core, &id))
            .await
    }

    #[zbus(name = "ListDestinationSnapshots")]
    async fn list_destination_snapshots(
        &self,
        destination_id: &str,
    ) -> Result<String, KesticDbusError> {
        let id = destination_id.to_string();
        self.blocking_json(move |core| list_destination_snapshots_unlocked(core, &id))
            .await
    }

    #[zbus(name = "ListAdoptableBackups")]
    async fn list_adoptable_backups(
        &self,
        destination_id: &str,
    ) -> Result<String, KesticDbusError> {
        let id = destination_id.to_string();
        self.blocking_json(move |core| list_adoptable_backups_unlocked(core, &id))
            .await
    }

    #[zbus(name = "GetRepositorySummary")]
    async fn get_repository_summary(
        &self,
        destination_id: &str,
    ) -> Result<String, KesticDbusError> {
        let id = destination_id.to_string();
        self.blocking_json(move |core| repository_summary_unlocked(core, &id))
            .await
    }

    #[zbus(name = "AdoptBackups")]
    async fn adopt_backups(
        &self,
        destination_id: &str,
        backup_ids_json: &str,
    ) -> Result<String, KesticDbusError> {
        let (id, ids) = (destination_id.to_string(), backup_ids_json.to_string());
        self.blocking_err(move |core| adopt_backups_async(core, &id, &ids))
            .await
    }

    #[zbus(name = "StartSnapshotQuery")]
    async fn start_snapshot_query(&self, request_json: &str) -> Result<String, KesticDbusError> {
        let req = request_json.to_string();
        self.blocking_err(move |core| start_snapshot_query_async(core, &req))
            .await
    }

    #[zbus(name = "StartRestore")]
    async fn start_restore(&self, request_json: &str) -> Result<String, KesticDbusError> {
        let req = request_json.to_string();
        self.blocking_err(move |core| start_restore_async(core, &req))
            .await
    }

    #[zbus(name = "MountDestination")]
    async fn mount_destination(
        &self,
        destination_id: &str,
        snapshot_id: &str,
    ) -> Result<String, KesticDbusError> {
        let (dest, snap) = (destination_id.to_string(), snapshot_id.to_string());
        self.blocking_json(move |core| super::service::mount_destination(core, &dest, &snap))
            .await
    }

    #[zbus(name = "UnmountDestination")]
    async fn unmount_destination(&self, destination_id: &str) -> Result<(), KesticDbusError> {
        let dest = destination_id.to_string();
        self.blocking_err(move |core| super::service::unmount_destination(core, &dest))
            .await
    }

    #[zbus(name = "ForceUnmountDestination")]
    async fn force_unmount_destination(&self, destination_id: &str) -> Result<(), KesticDbusError> {
        let dest = destination_id.to_string();
        self.blocking_err(move |core| super::service::force_unmount_destination(core, &dest))
            .await
    }

    #[zbus(name = "EjectDestination")]
    async fn eject_destination(&self, destination_id: &str) -> Result<String, KesticDbusError> {
        let dest = destination_id.to_string();
        self.blocking_json(move |core| super::service::eject_destination(core, &dest))
            .await
    }

    #[zbus(name = "GetSnapshotQueryStatus")]
    fn get_snapshot_query_status(
        &self,
        query_id: &str,
        page_json: &str,
    ) -> Result<String, KesticDbusError> {
        // The page is cut without the daemon's lock: filtering a long list takes a while.
        let status = self
            .core
            .lock_unpoisoned()
            .snapshot_query_status(query_id, page_json)?;
        to_json_arg(&status.page()?)
    }

    #[zbus(name = "CancelSnapshotQuery")]
    fn cancel_snapshot_query(&self, query_id: &str) -> Result<(), KesticDbusError> {
        Ok(self
            .core
            .lock_unpoisoned()
            .cancel_snapshot_query(query_id)?)
    }

    #[zbus(name = "TestDestinationConnection")]
    async fn test_destination_connection(
        &self,
        dest_json: &str,
        mode: &str,
        repo_password: &str,
        backend_secrets_json: &str,
    ) -> Result<String, KesticDbusError> {
        let form = DestinationForm::new(dest_json, mode, repo_password, backend_secrets_json);
        self.test_destination_connection_impl(form).await
    }

    #[zbus(name = "AddDestination")]
    async fn add_destination(
        &self,
        dest_json: &str,
        mode: &str,
        repo_password: &str,
        backend_secrets_json: &str,
    ) -> Result<String, KesticDbusError> {
        let form = DestinationForm::new(dest_json, mode, repo_password, backend_secrets_json);
        self.add_destination_impl(form).await
    }

    #[zbus(name = "ConnectDestination")]
    async fn connect_destination(
        &self,
        dest_json: &str,
        repo_password: String,
        backend_secrets_json: &str,
        as_recovery_passphrase: bool,
    ) -> Result<String, KesticDbusError> {
        let (dest_json, backend_secrets_json) =
            (dest_json.to_string(), backend_secrets_json.to_string());
        let entered = SecretText::from_string(repo_password);
        self.blocking_publish_json(move |core| {
            connect_destination_unlocked(
                core,
                &dest_json,
                entered,
                &backend_secrets_json,
                as_recovery_passphrase,
            )
        })
        .await
    }

    #[zbus(name = "RemoveOldDailyKey")]
    async fn remove_old_daily_key(
        &self,
        dest_id: &str,
        key_id: &str,
        removal_token: &str,
    ) -> Result<(), KesticDbusError> {
        let (dest_id, key_id, removal_token) = (
            dest_id.to_string(),
            key_id.to_string(),
            removal_token.to_string(),
        );
        self.blocking_publish(move |core| {
            remove_old_daily_key_unlocked(core, &dest_id, &key_id, &removal_token)
        })
        .await
    }

    #[zbus(name = "DismissOldDailyKeyOffer")]
    async fn dismiss_old_daily_key_offer(
        &self,
        removal_token: &str,
    ) -> Result<(), KesticDbusError> {
        let removal_token = removal_token.to_string();
        self.blocking(move |core| dismiss_old_daily_key_offer_unlocked(core, &removal_token))
            .await?;
        Ok(())
    }

    #[zbus(name = "UpdateDestination")]
    async fn update_destination(
        &self,
        dest_json: &str,
        mode: &str,
        repo_password: &str,
        backend_secrets_json: &str,
        verify_connection: bool,
        revision: &str,
    ) -> Result<String, KesticDbusError> {
        let form = DestinationForm::new(dest_json, mode, repo_password, backend_secrets_json);
        self.update_destination_impl(form, verify_connection, revision.to_string())
            .await
    }

    /// Creates or renews the recovery kit of a destination; the GUI generated `passphrase` and
    /// the user confirmed the kit as stored safely. `replaces_key_id` is the kit the caller
    /// showed as the one to replace, empty for a first kit. The passphrase leaves the daemon with
    /// this call.
    #[zbus(name = "ActivateRecoveryKit")]
    async fn activate_recovery_kit(
        &self,
        dest_id: &str,
        passphrase: String,
        stored_safely: bool,
        replaces_key_id: &str,
    ) -> Result<(), KesticDbusError> {
        let request = KitRequest {
            dest_id: dest_id.to_string(),
            stored_safely,
            replaces_key_id: replaces_key_id.to_string(),
        };
        let secret = SecretText::from_string(passphrase);
        self.blocking_publish(move |core| activate_recovery_kit_unlocked(core, &request, secret))
            .await
    }

    /// Removes the key a destination has recorded as due for removal.
    #[zbus(name = "RemoveKey")]
    async fn remove_key(&self, dest_id: &str, key_id: &str) -> Result<(), KesticDbusError> {
        let (id, key) = (dest_id.to_string(), key_id.to_string());
        self.blocking_publish(move |core| remove_key_unlocked(core, &id, &key))
            .await
    }

    /// Verifies an entered recovery kit passphrase without storing it.
    #[zbus(name = "TestRecoveryKit")]
    async fn test_recovery_kit(
        &self,
        dest_id: &str,
        passphrase: String,
    ) -> Result<String, KesticDbusError> {
        let id = dest_id.to_string();
        let secret = SecretText::from_string(passphrase);
        let (dto, publication) = self
            .blocking_err(move |core| crate::service::test_recovery_kit_unlocked(core, &id, secret))
            .await?;
        if let Some(publication) = publication {
            publication.publish_async().await;
        }
        to_json_arg(&dto)
    }

    /// Sets the global periodic recovery kit test reminder interval (`0`, `6`, or `12` months).
    #[zbus(name = "SetRecoveryKitReminder")]
    async fn set_recovery_kit_reminder(&self, interval_months: u32) -> Result<(), KesticDbusError> {
        self.mutate_unit(|core| core.set_recovery_kit_reminder(interval_months))
            .await
    }

    /// Changes the repository password of a destination via the crash-safe key write path.
    #[zbus(name = "ChangeRepositoryPassword")]
    async fn change_repository_password(
        &self,
        dest_id: &str,
        new_password: String,
    ) -> Result<(), KesticDbusError> {
        let id = dest_id.to_string();
        let secret = SecretText::from_string(new_password);
        self.blocking_publish(move |core| change_repository_password_unlocked(core, &id, secret))
            .await
    }

    #[zbus(name = "UpdateDestinationPassword")]
    async fn update_destination_password(
        &self,
        dest_id: &str,
        new_password: &str,
    ) -> Result<(), KesticDbusError> {
        let (id, pw) = (dest_id.to_string(), new_password.to_string());
        self.blocking_publish(move |core| update_destination_password_unlocked(core, &id, &pw))
            .await
    }

    #[zbus(name = "TrustHostKey")]
    async fn trust_host_key(&self, host_key_id: &str) -> Result<(), KesticDbusError> {
        let id = host_key_id.to_string();
        self.blocking_err(move |core| trust_host_key_unlocked(core, &id))
            .await
    }

    #[zbus(name = "ReplaceHostKey")]
    async fn replace_host_key(&self, host_key_id: &str) -> Result<(), KesticDbusError> {
        let id = host_key_id.to_string();
        self.blocking_err(move |core| replace_host_key_unlocked(core, &id))
            .await
    }

    #[zbus(name = "RemoveDestination")]
    async fn remove_destination(&self, dest_id: &str) -> Result<(), KesticDbusError> {
        let id = dest_id.to_string();
        self.blocking_publish(move |core| remove_destination_unlocked(core, &id))
            .await
    }

    #[zbus(name = "AddBackup")]
    async fn add_backup(&self, backup_json: &str) -> Result<String, KesticDbusError> {
        self.mutate(|core| core.add_backup(backup_json)).await
    }

    #[zbus(name = "UpdateBackup")]
    async fn update_backup(
        &self,
        backup_json: &str,
        revision: &str,
    ) -> Result<String, KesticDbusError> {
        self.mutate(|core| core.update_backup(backup_json, revision))
            .await
    }

    #[zbus(name = "RenameBackup")]
    async fn rename_backup(&self, backup_id: &str, new_name: &str) -> Result<(), KesticDbusError> {
        self.mutate_unit(|core| core.rename_backup(backup_id, new_name))
            .await
    }

    #[zbus(name = "ReassignBackup")]
    async fn reassign_backup(
        &self,
        backup_id: &str,
        new_dest_id: &str,
    ) -> Result<(), KesticDbusError> {
        self.mutate_unit(|core| core.reassign_backup(backup_id, new_dest_id))
            .await
    }

    #[zbus(name = "RemoveBackup")]
    async fn remove_backup(&self, backup_id: &str) -> Result<(), KesticDbusError> {
        self.mutate_unit(|core| core.remove_backup(backup_id)).await
    }

    #[zbus(name = "SetResticProvider")]
    async fn set_restic_provider(&self, provider_json: &str) -> Result<String, KesticDbusError> {
        let pj = provider_json.to_string();
        self.blocking_publish_json(move |core| set_restic_provider_unlocked(core, &pj))
            .await
    }

    #[zbus(name = "SetExpertMode")]
    async fn set_expert_mode(&self, enabled: bool) -> Result<(), KesticDbusError> {
        self.mutate_unit(|core| core.set_expert_mode(enabled)).await
    }

    #[zbus(name = "StartBackup")]
    async fn start_backup(&self, backup_id: &str) -> Result<String, KesticDbusError> {
        let id = backup_id.to_string();
        self.blocking_err(move |core| start_backup_async(core, &id))
            .await
    }

    #[zbus(name = "StartAllBackups")]
    async fn start_all_backups(&self) -> Result<String, KesticDbusError> {
        let res = self.blocking(start_all_backups_async).await?;
        to_json_arg(&res)
    }

    #[zbus(name = "CancelRun")]
    fn cancel_run(&self, run_id: &str) -> Result<(), KesticDbusError> {
        Ok(self.core.lock_unpoisoned().cancel_run(run_id)?)
    }

    #[zbus(name = "CheckAvailability")]
    async fn check_availability(&self, force: bool) -> Result<String, KesticDbusError> {
        let avail = self
            .blocking(move |core| refresh_availability_unlocked(core, force))
            .await?;
        self.publish_current().await;
        to_json_arg(&avail)
    }

    #[zbus(name = "WindowActive")]
    async fn window_active(&self, active: bool, page: &str) -> Result<(), KesticDbusError> {
        self.core
            .lock_unpoisoned()
            .set_window_active_state(active, page);
        self.publish_current().await;
        if active {
            trigger_background_availability_probe(Arc::clone(&self.core));
        }
        Ok(())
    }

    #[zbus(name = "WindowClosed")]
    async fn window_closed(&self) -> Result<(), KesticDbusError> {
        window_closed(&self.core);
        Ok(())
    }

    // The zbus interface macro passes the message header by value.
    #[allow(clippy::needless_pass_by_value)]
    #[zbus(name = "RegisterGui")]
    fn register_gui(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> Result<(), KesticDbusError> {
        if let Some(sender) = header.sender() {
            self.core.lock_unpoisoned().registered_gui_sender = Some(sender.as_str().to_string());
        }
        Ok(())
    }

    // The zbus interface macro passes the message header by value.
    #[allow(clippy::needless_pass_by_value)]
    #[zbus(name = "ConfirmQuit")]
    fn confirm_quit(
        &self,
        #[zbus(header)] header: zbus::message::Header<'_>,
    ) -> Result<(), KesticDbusError> {
        let sender = header.sender().map_or("unknown", |s| s.as_str());
        eprintln!("kestic-daemon: quit confirmed by {sender}");
        self.core.lock_unpoisoned().request_shutdown();
        Ok(())
    }

    #[zbus(name = "UnlockSecretStore")]
    async fn unlock_secret_store(&self) -> Result<bool, KesticDbusError> {
        self.unlock_secret_store_impl().await
    }

    #[zbus(name = "DetectSource")]
    async fn detect_source(&self, path: &str) -> Result<String, KesticDbusError> {
        let path = path.to_string();
        self.blocking_json(move |core| detect_source_unlocked(core, &path))
            .await
    }

    #[zbus(name = "MountsBelowSource")]
    async fn mounts_below_source(
        &self,
        source_path: &str,
        one_file_system: bool,
    ) -> Result<String, KesticDbusError> {
        let source_path = source_path.to_string();
        self.blocking_json(move |core| {
            mounts_below_source_unlocked(core, &source_path, one_file_system)
        })
        .await
    }

    #[zbus(name = "CheckNestedSources")]
    fn check_nested_sources(
        &self,
        candidate_id: &str,
        candidate_path: &str,
        destination_id: &str,
    ) -> Result<String, KesticDbusError> {
        let guard = self.core.lock_unpoisoned();
        to_json_arg(&guard.check_nested_sources(candidate_id, candidate_path, destination_id)?)
    }

    #[zbus(name = "LintExcludes")]
    fn lint_excludes(&self, excludes_json: &str) -> Result<String, KesticDbusError> {
        to_json_arg(&self.core.lock_unpoisoned().lint_excludes(excludes_json)?)
    }

    #[zbus(name = "TestExcludePath")]
    fn test_exclude_path(
        &self,
        backup_id: &str,
        excludes_json: &str,
        test_path: &str,
    ) -> Result<String, KesticDbusError> {
        let guard = self.core.lock_unpoisoned();
        to_json_arg(&guard.test_exclude_path(backup_id, excludes_json, test_path)?)
    }

    #[zbus(name = "StartRetentionPreview")]
    async fn start_retention_preview(
        &self,
        backup_id: &str,
        retention_json: &str,
    ) -> Result<String, KesticDbusError> {
        let (id, ret) = (backup_id.to_string(), retention_json.to_string());
        self.blocking_err(move |core| start_retention_preview_async(core, &id, &ret))
            .await
    }

    #[zbus(name = "CancelRetentionPreview")]
    fn cancel_retention_preview(&self, preview_id: &str) -> Result<(), KesticDbusError> {
        Ok(self
            .core
            .lock_unpoisoned()
            .cancel_retention_preview(preview_id)?)
    }

    #[zbus(name = "GetRetentionPreviewStatus")]
    fn get_retention_preview_status(&self, preview_id: &str) -> Result<String, KesticDbusError> {
        to_json_arg(
            &self
                .core
                .lock_unpoisoned()
                .get_retention_preview_status(preview_id)?,
        )
    }

    #[zbus(name = "StartBackupDryRun")]
    async fn start_backup_dry_run(
        &self,
        backup_id: &str,
        excludes_json: &str,
    ) -> Result<String, KesticDbusError> {
        let (id, ex) = (backup_id.to_string(), excludes_json.to_string());
        self.blocking_err(move |core| start_backup_dry_run_async(core, &id, &ex))
            .await
    }

    #[zbus(name = "StartDraftBackupDryRun")]
    async fn start_draft_backup_dry_run(
        &self,
        source_path: &str,
        excludes_json: &str,
        destination_local_path: &str,
    ) -> Result<String, KesticDbusError> {
        let (src, ex, dest) = (
            source_path.to_string(),
            excludes_json.to_string(),
            destination_local_path.to_string(),
        );
        self.blocking_err(move |core| start_draft_backup_dry_run_async(core, &src, &ex, &dest))
            .await
    }

    #[zbus(name = "CancelBackupDryRun")]
    fn cancel_backup_dry_run(&self, preview_id: &str) -> Result<(), KesticDbusError> {
        Ok(self
            .core
            .lock_unpoisoned()
            .cancel_backup_dry_run(preview_id)?)
    }

    #[zbus(name = "GetBackupDryRunStatus")]
    fn get_backup_dry_run_status(&self, preview_id: &str) -> Result<String, KesticDbusError> {
        to_json_arg(
            &self
                .core
                .lock_unpoisoned()
                .get_backup_dry_run_status(preview_id)?,
        )
    }

    #[zbus(name = "StartResticInstall")]
    async fn start_restic_install(&self) -> Result<String, KesticDbusError> {
        self.blocking_err(start_restic_install_async).await
    }

    #[zbus(name = "RemoveAppManagedRestic")]
    async fn remove_app_managed_restic(&self) -> Result<(), KesticDbusError> {
        self.blocking_err(remove_app_managed_restic).await
    }

    #[zbus(name = "GetResticInstallStatus")]
    fn get_restic_install_status(&self, install_id: &str) -> Result<String, KesticDbusError> {
        to_json_arg(
            &self
                .core
                .lock_unpoisoned()
                .get_restic_install_status(install_id)?,
        )
    }

    #[zbus(name = "CancelResticInstall")]
    fn cancel_restic_install(&self, install_id: &str) -> Result<(), KesticDbusError> {
        Ok(self
            .core
            .lock_unpoisoned()
            .cancel_restic_install(install_id)?)
    }

    #[zbus(name = "FormatExcludeRuleForItem")]
    async fn format_exclude_rule_for_item(
        &self,
        item_path: &str,
    ) -> Result<String, KesticDbusError> {
        self.format_exclude_rule_for_item_impl(item_path).await
    }

    #[zbus(name = "AddExcludeRuleForItem")]
    async fn add_exclude_rule_for_item(
        &self,
        backup_id: &str,
        item_path: &str,
    ) -> Result<String, KesticDbusError> {
        let (id, item) = (backup_id.to_string(), item_path.to_string());
        self.blocking_publish_json(move |core| add_exclude_rule_for_item_unlocked(core, &id, &item))
            .await
    }

    #[zbus(name = "RunDestinationMaintenance")]
    async fn run_destination_maintenance(
        &self,
        destination_id: &str,
    ) -> Result<String, KesticDbusError> {
        let id = destination_id.to_string();
        self.blocking_err(move |core| run_destination_maintenance_async(core, &id))
            .await
    }

    #[zbus(name = "StartDeleteSnapshotsPreview")]
    async fn start_delete_snapshots_preview(
        &self,
        destination_id: &str,
        snapshot_ids_json: &str,
    ) -> Result<String, KesticDbusError> {
        let (id, ids) = (destination_id.to_string(), snapshot_ids_json.to_string());
        self.blocking_err(move |core| start_delete_snapshots_preview_async(core, &id, &ids))
            .await
    }

    #[zbus(name = "GetDeleteSnapshotsPreviewStatus")]
    async fn get_delete_snapshots_preview_status(
        &self,
        preview_id: &str,
    ) -> Result<String, KesticDbusError> {
        to_json_arg(
            &self
                .core
                .lock_unpoisoned()
                .get_delete_snapshots_preview_status(preview_id)?,
        )
    }

    #[zbus(name = "CancelDeleteSnapshotsPreview")]
    async fn cancel_delete_snapshots_preview(
        &self,
        preview_id: &str,
    ) -> Result<(), KesticDbusError> {
        Ok(self
            .core
            .lock_unpoisoned()
            .cancel_delete_snapshots_preview(preview_id)?)
    }

    #[zbus(name = "DeleteSnapshots")]
    async fn delete_snapshots(
        &self,
        destination_id: &str,
        snapshot_ids_json: &str,
        preview_id: &str,
    ) -> Result<String, KesticDbusError> {
        let (id, ids, p_id) = (
            destination_id.to_string(),
            snapshot_ids_json.to_string(),
            preview_id.to_string(),
        );
        self.blocking_err(move |core| delete_snapshots_async(core, &id, &ids, &p_id))
            .await
    }

    #[zbus(name = "GetForeignCleanupInventory")]
    async fn get_foreign_cleanup_inventory(
        &self,
        destination_id: &str,
    ) -> Result<String, KesticDbusError> {
        let id = destination_id.to_string();
        self.blocking_json(move |core| get_foreign_cleanup_inventory_unlocked(core, &id))
            .await
    }

    #[zbus(name = "StartForeignCleanupPreview")]
    async fn start_foreign_cleanup_preview(
        &self,
        destination_id: &str,
        foreign_backup_ids_json: &str,
        orphaned_meta_old_ids_json: &str,
    ) -> Result<String, KesticDbusError> {
        let (id, f_ids, o_ids) = (
            destination_id.to_string(),
            foreign_backup_ids_json.to_string(),
            orphaned_meta_old_ids_json.to_string(),
        );
        self.blocking_err(move |core| {
            start_foreign_cleanup_preview_async(core, &id, &f_ids, &o_ids)
        })
        .await
    }

    #[zbus(name = "GetForeignCleanupPreviewStatus")]
    async fn get_foreign_cleanup_preview_status(
        &self,
        preview_id: &str,
    ) -> Result<String, KesticDbusError> {
        to_json_arg(
            &self
                .core
                .lock_unpoisoned()
                .get_foreign_cleanup_preview_status(preview_id)?,
        )
    }

    #[zbus(name = "CancelForeignCleanupPreview")]
    async fn cancel_foreign_cleanup_preview(
        &self,
        preview_id: &str,
    ) -> Result<(), KesticDbusError> {
        Ok(self
            .core
            .lock_unpoisoned()
            .cancel_foreign_cleanup_preview(preview_id)?)
    }

    #[zbus(name = "ExecuteForeignCleanup")]
    async fn execute_foreign_cleanup(
        &self,
        destination_id: &str,
        foreign_backup_ids_json: &str,
        orphaned_meta_old_ids_json: &str,
        preview_id: &str,
    ) -> Result<String, KesticDbusError> {
        let (id, f_ids, o_ids, p_id) = (
            destination_id.to_string(),
            foreign_backup_ids_json.to_string(),
            orphaned_meta_old_ids_json.to_string(),
            preview_id.to_string(),
        );
        self.blocking_err(move |core| {
            execute_foreign_cleanup_async(core, &id, &f_ids, &o_ids, &p_id)
        })
        .await
    }

    #[zbus(name = "PauseGlobal")]
    async fn pause_global(&self, duration_json: &str) -> Result<(), KesticDbusError> {
        self.mutate_unit(|core| core.pause_global(duration_json))
            .await
    }

    #[zbus(name = "ResumeGlobal")]
    async fn resume_global(&self) -> Result<(), KesticDbusError> {
        self.mutate(DaemonCore::resume_global).await?;
        self.blocking(drain_queued_backups_async).await?;
        Ok(())
    }

    #[zbus(name = "PauseBackup")]
    async fn pause_backup(
        &self,
        backup_id: &str,
        duration_json: &str,
    ) -> Result<(), KesticDbusError> {
        self.mutate_unit(|core| core.pause_backup(backup_id, duration_json))
            .await
    }

    #[zbus(name = "ResumeBackup")]
    async fn resume_backup(&self, backup_id: &str) -> Result<(), KesticDbusError> {
        self.mutate(|core| core.resume_backup(backup_id)).await?;
        self.blocking(drain_queued_backups_async).await?;
        Ok(())
    }

    #[zbus(name = "StartBackupOverride")]
    async fn start_backup_override(&self, backup_id: &str) -> Result<String, KesticDbusError> {
        let id = backup_id.to_string();
        self.blocking_err(move |core| start_backup_override_async(core, &id))
            .await
    }

    #[zbus(name = "UnlockDestination")]
    async fn unlock_destination(&self, destination_id: &str) -> Result<u32, KesticDbusError> {
        let id = destination_id.to_string();
        let count = self
            .blocking_err(move |core| unlock_destination_async(core, &id))
            .await?;

        self.publish_current().await;
        Ok(count)
    }

    #[zbus(name = "PreviewDestinationMaintenance")]
    async fn preview_destination_maintenance(
        &self,
        destination_id: &str,
    ) -> Result<String, KesticDbusError> {
        let id = destination_id.to_string();
        self.blocking_json(move |core| preview_destination_maintenance_unlocked(core, &id))
            .await
    }

    #[zbus(name = "UpdateDestinationMaintenance")]
    async fn update_destination_maintenance(
        &self,
        destination_id: &str,
        maintenance_json: &str,
    ) -> Result<(), KesticDbusError> {
        self.mutate_unit(|core| {
            core.update_destination_maintenance(destination_id, maintenance_json)
        })
        .await
    }

    #[zbus(name = "UpdateDestinationUntaggedRetention")]
    async fn update_destination_untagged_retention(
        &self,
        destination_id: &str,
        config_json: &str,
    ) -> Result<(), KesticDbusError> {
        self.mutate_unit(|core| {
            core.update_destination_untagged_retention(destination_id, config_json)
        })
        .await
    }

    #[zbus(name = "UpdateSettings")]
    async fn update_settings(
        &self,
        default_overdue_threshold: u32,
        notifications_json: &str,
        manual_only_hint_days: u32,
    ) -> Result<(), KesticDbusError> {
        self.mutate_unit(|core| {
            core.update_settings(
                default_overdue_threshold,
                notifications_json,
                manual_only_hint_days,
            )
        })
        .await
    }

    #[zbus(name = "ListKnownNetworks")]
    async fn list_known_networks(&self) -> Result<String, KesticDbusError> {
        self.list_known_networks_impl().await
    }

    /// Destination types with «ready» or «needs installation», checked anew on every call
    /// against the `PATH` the daemon starts restic with.
    #[zbus(name = "ListDestinationTypes")]
    async fn list_destination_types(&self) -> Result<String, KesticDbusError> {
        self.list_destination_types_impl().await
    }

    /// Mounted removable drives from UDisks2, offered by the destination type «External Drive».
    #[zbus(name = "ListRemovableDrives")]
    async fn list_removable_drives(&self) -> Result<String, KesticDbusError> {
        self.list_removable_drives_impl().await
    }

    #[zbus(signal, name = "StatusChanged")]
    async fn status_changed(
        ctxt: &SignalEmitter<'_>,
        overall_status_json: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal, name = "RunUpdated")]
    async fn run_updated(ctxt: &SignalEmitter<'_>, run_json: &str) -> zbus::Result<()>;

    #[zbus(signal, name = "RunProgress")]
    async fn run_progress(ctxt: &SignalEmitter<'_>, progress_json: &str) -> zbus::Result<()>;

    #[zbus(signal, name = "ManualRunBlocked")]
    async fn manual_run_blocked(
        ctxt: &SignalEmitter<'_>,
        backup_id: &str,
        reason: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal, name = "ShowWindowRequested")]
    async fn show_window_requested(ctxt: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal, name = "ToggleWindowRequested")]
    async fn toggle_window_requested(ctxt: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal, name = "ShowAboutRequested")]
    async fn show_about_requested(ctxt: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal, name = "ShowRestoreRequested")]
    async fn show_restore_requested(ctxt: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal, name = "ShowRunRequested")]
    async fn show_run_requested(
        ctxt: &SignalEmitter<'_>,
        run_id: &str,
        fix: bool,
    ) -> zbus::Result<()>;

    #[zbus(signal, name = "ShowBackupRequested")]
    async fn show_backup_requested(ctxt: &SignalEmitter<'_>, backup_id: &str) -> zbus::Result<()>;

    #[zbus(signal, name = "QuitConfirmationRequested")]
    async fn quit_confirmation_requested(
        ctxt: &SignalEmitter<'_>,
        has_running_run: bool,
        running_backup_name: &str,
    ) -> zbus::Result<()>;
}

pub(crate) fn start_dbus_server(
    bus_name: &str,
    core: Arc<Mutex<DaemonCore>>,
) -> Result<InstanceAcquire, String> {
    let dbus_service = KesticDbusV1Service::new(core);
    SingleInstanceLock::acquire_with_interface(bus_name, dbus_service)
        .map_err(|err| format!("failed to acquire D-Bus name `{bus_name}`: {err}"))
}

#[cfg(test)]
mod tests;
