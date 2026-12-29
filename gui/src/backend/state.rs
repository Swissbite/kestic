// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Daemon connection, state synchronization, event polling, and availability checks
//! for [`super::qobject::KesticApp`].

use super::daemon_call::Lane;
use super::qobject;
use crate::backup::summary_texts::{format_pause_line, format_relative_time};
use crate::daemon_client::initialize_and_sync;
use crate::daemon_events::{attach_gui_thread, request_refresh, start_daemon_in_background};
use crate::i18n::{daemon_unavailable_text, i18n, tr};
use crate::overview::announcements::{Announcement, RunAnnouncer};
use crate::overview::overall_text::{
    back_up_all_hint, localized_blocking_message, overall_headline, overall_headline_for,
    overall_subtitle,
};
use crate::settings::restic_install_view::onboarding_restic_version_message;
use crate::settings::restic_section_view::{PendingSwitch, restic_section_view};
use crate::state_cache::{
    BlockedAction, DetailRequest, WindowRequest, lookup_backup_summary, shared_state,
};
use crate::status_texts::{
    format_overall_visual, localized_condition_override_message, localized_manual_block_message,
    localized_unmet_conditions,
};
use crate::time_texts::{current_now, daemon_now};
use crate::ui_texts::GuiText;
use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::QString;
use kestic_core::manual_hint::DEFAULT_MANUAL_ONLY_HINT_DAYS;
use kestic_core::model::ResticProvider;
use kestic_core::sync::LockUnpoisoned;
use kestic_daemon::dbus_api::DaemonStateDto;
use kestic_i18n::codes::BlockedReason;
use kestic_i18n::messages::overall_subtitle as overall_subtitle_message;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};

/// Counts the calls of `window_active`, so a queued call knows whether a newer one came.
static WINDOW_GENERATION: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
pub struct KesticAppRust {
    /// Runs of each backup in the last state, to announce what changed.
    pub(super) run_announcer: RunAnnouncer,
    pub(super) in_flight_ejects: std::collections::HashSet<String>,
    pub(super) has_config_file: bool,
    pub(super) expert_mode: bool,
    pub(super) daemon_version: QString,
    pub(super) daemon_build_commit: QString,
    pub(super) daemon_reachable: bool,
    pub(super) daemon_usable: bool,
    pub(super) state_loading: bool,
    pub(super) restic_valid: bool,
    pub(super) restic_version: QString,
    pub(super) restic_binary_path: QString,
    pub(super) restic_provider_kind: QString,
    pub(super) restic_source_text: QString,
    pub(super) restic_version_text: QString,
    pub(super) restic_program_text: QString,
    pub(super) restic_available_text: QString,
    pub(super) restic_problem_text: QString,
    pub(super) restic_problem_detail: QString,
    pub(super) restic_explain_minimum: bool,
    pub(super) onboarding_restic_message: QString,
    pub(super) restic_offer_switch: bool,
    pub(super) restic_offer_remove: bool,
    pub(super) restic_uses_app_managed: bool,
    pub(super) restic_app_managed_installed: bool,
    /// Why the last switch or removal in the restic section failed.
    pub(super) restic_action_error: QString,
    pub(super) restic_offer_download: bool,
    pub(super) restic_offer_update: bool,
    pub(super) restic_offer_enabled: bool,
    /// `""` before the first installation of this session, else the state of the last one.
    pub(super) restic_install_state: QString,
    pub(super) restic_install_phase_text: QString,
    pub(super) restic_install_progress: f64,
    pub(super) restic_install_cancellable: bool,
    pub(super) restic_install_result: QString,
    pub(super) restic_install_error: QString,
    pub(super) restic_install_error_detail: QString,
    /// `install_id` of the last installation started from this GUI.
    pub(super) restic_install_id: String,
    /// The switch to «Managed by Kestic» that waits for the installation the source dialog
    /// started.
    pub(super) restic_switch_after_install: PendingSwitch,
    /// An installation was asked for and its id has not arrived yet.
    pub(super) restic_install_starting: bool,
    /// A status of the installation was asked for and has not arrived yet.
    pub(super) restic_install_polling: bool,
    pub(super) blocking_kind: QString,
    pub(super) blocking_message: QString,
    pub(super) overall_headline: QString,
    pub(super) overall_subtitle: QString,
    pub(super) overall_icon: QString,
    pub(super) overall_color_kind: QString,
    pub(super) backups_have_attention: bool,
    pub(super) destinations_have_attention: bool,
    pub(super) has_unreachable_destination: bool,
    pub(super) backups_count: i32,
    pub(super) back_up_all_hint: QString,
    pub(super) manual_run_blocked_message: QString,
    pub(super) connection_test_ok: bool,
    pub(super) connection_test_message: QString,
    pub(super) connection_test_error_kind: QString,
    pub(super) change_password_error_kind: QString,
    pub(super) connection_test_note: QString,
    /// `HostKeyDto` as JSON when the last connection test reported `unknown_host_key`, else
    /// empty.
    pub(super) connection_test_host_key: QString,
    pub(super) connection_test_detected_mode: QString,
    pub(super) selected_run_id: QString,
    pub(super) selected_run_title: QString,
    pub(super) selected_run_status_line: QString,
    pub(super) selected_run_subtitle: QString,
    pub(super) selected_run_status_icon: QString,
    pub(super) selected_run_status_color: QString,
    pub(super) selected_run_result_summary: QString,
    pub(super) selected_run_error_summary: QString,
    pub(super) selected_run_error_kind: QString,
    pub(super) selected_run_error_action: QString,
    pub(super) selected_run_error_raw: QString,
    pub(super) selected_run_unreadable_json: QString,
    /// Rows of the clean-up table of a maintenance run (`prune --json`), as JSON.
    pub(super) selected_run_clean_up_json: QString,
    pub(super) selected_run_commands_json: QString,
    pub(super) selected_run_transparent_command: QString,
    pub(super) selected_run_log_path: QString,
    pub(super) selected_run_backup_id: QString,
    pub(super) selected_run_destination_id: QString,
    pub(super) selected_run_destination_name: QString,
    pub(super) last_action_error: QString,
    pub(super) active_mount_count: i32,
    pub(super) active_mounts_json: QString,
    pub(super) mount_busy: bool,
    pub(super) mount_error_text: QString,
    pub(super) mount_busy_destination_id: QString,
    pub(super) mount_just_succeeded: bool,
    pub(super) show_about_on_start: bool,
    pub(super) show_restore_on_start: bool,
    pub(super) show_run_on_start: QString,
    pub(super) show_run_fix_on_start: bool,
    pub(super) show_backup_on_start: QString,
    pub(super) quit_has_running_run: bool,
    pub(super) quit_running_backup_name: QString,
    pub(super) dry_run_error: QString,
    pub(super) dry_run_error_kind: QString,
    pub(super) retention_preview_error: QString,
    pub(super) retention_preview_error_kind: QString,
    pub(super) delete_preview_error: QString,
    pub(super) delete_preview_error_kind: QString,
    pub(super) foreign_cleanup_preview_error: QString,
    pub(super) global_paused: bool,
    pub(super) global_paused_line: QString,
    pub(super) default_overdue_threshold: i32,
    pub(super) manual_only_hint_days: i32,
    pub(super) recovery_kit_reminder_months: i32,
    pub(super) notif_on_error: bool,
    pub(super) notif_on_warning: bool,
    pub(super) notif_on_overdue: bool,
    pub(super) notif_on_maintenance_failed: bool,
    pub(super) notif_on_restic_update: bool,
    pub(super) start_all_skipped_message: QString,
    pub(super) condition_override_backup_id: QString,
    pub(super) condition_override_backup_name: QString,
    pub(super) condition_override_message: QString,
    pub(super) maintenance_preview_loading: bool,
    pub(super) restore_overview_loading: bool,
    pub(super) restore_snapshots_loading: bool,
    pub(super) restore_snapshots_backup_id: QString,
    pub(super) restore_snapshots_error: QString,
    pub(super) restore_snapshots_error_kind: QString,
    pub(super) restore_snapshots_error_icon: QString,
    pub(super) restore_snapshots_stale_marker: QString,
    pub(super) restore_snapshots_stale: bool,
}

impl qobject::KesticApp {
    pub(super) fn initialize(mut self: Pin<&mut Self>) {
        attach_gui_thread(self.qt_thread());
        initialize_and_sync();
        self.as_mut().apply_cached_state();
        let (show_quit, show_about, show_restore, show_detail) = {
            let guard = shared_state().lock_unpoisoned();
            (
                guard.launch.show_quit_dialog_on_start,
                guard.launch.show_about_on_start,
                guard.launch.show_restore_on_start,
                guard.launch.show_detail_on_start.clone(),
            )
        };
        self.as_mut().set_show_about_on_start(show_about);
        self.as_mut().set_show_restore_on_start(show_restore);
        match show_detail {
            Some(DetailRequest::Run { run_id, fix }) => {
                self.as_mut().set_show_run_on_start(QString::from(&run_id));
                self.as_mut().set_show_run_fix_on_start(fix);
            }
            Some(DetailRequest::Backup(backup_id)) => {
                self.as_mut()
                    .set_show_backup_on_start(QString::from(&backup_id));
            }
            None => {}
        }
        if show_quit {
            let (has_running, running_name) = {
                let mut guard = shared_state().lock_unpoisoned();
                // The first state may still be on its way; it fills in the running backup.
                guard.quit_dialog_waits_for_state = guard.state.is_none();
                running_backup(guard.state.as_ref())
            };
            self.as_mut().set_quit_has_running_run(has_running);
            self.as_mut()
                .set_quit_running_backup_name(QString::from(&running_name));
            self.as_mut()
                .quit_confirmation_requested(has_running, QString::from(&running_name));
        }
    }

    /// Takes over what the background threads noted: they wake the Qt thread for it.
    pub(crate) fn poll_events(mut self: Pin<&mut Self>) {
        let (
            progress_dirty,
            blocked,
            window_requests,
            show_about,
            quit_req,
            maint_preview,
            show_restore,
        ) = {
            let mut guard = shared_state().lock_unpoisoned();
            let pd = guard.progress_dirty;
            guard.progress_dirty = false;
            let blocked = guard.pending_blocked.take();
            let win_reqs = std::mem::take(&mut guard.pending_window_requests);
            let sa = std::mem::take(&mut guard.pending_show_about);
            let show_restore = std::mem::take(&mut guard.pending_show_restore);
            let qr = guard.pending_quit.take();
            let mp = guard
                .maintenance_preview
                .take()
                .filter(|(seq, _, _)| *seq == guard.maintenance_preview_seq);
            (pd, blocked, win_reqs, sa, qr, mp, show_restore)
        };

        let fetched = std::mem::take(&mut shared_state().lock_unpoisoned().state_fetched);
        if fetched {
            self.as_mut().apply_cached_state();
        } else if progress_dirty {
            self.as_mut().models_updated();
            self.as_mut().apply_overall_texts();
        }

        if let Some((backup_id, reason)) = blocked {
            self.as_mut().handle_pending_blocked(&backup_id, reason);
        }

        for req in window_requests {
            match req {
                WindowRequest::Show => self.as_mut().show_window_requested(),
                WindowRequest::Toggle => self.as_mut().toggle_window_requested(),
            }
        }

        if show_about {
            self.as_mut().about_requested();
        }

        if show_restore {
            self.as_mut().restore_tab_requested();
        }

        let show_detail = shared_state().lock_unpoisoned().pending_show_detail.take();
        match show_detail {
            Some(DetailRequest::Run { run_id, fix }) => {
                self.as_mut()
                    .run_detail_requested(QString::from(&run_id), fix);
            }
            Some(DetailRequest::Backup(backup_id)) => {
                self.as_mut()
                    .backup_detail_requested(QString::from(&backup_id));
            }
            None => {}
        }

        if let Some((has_running, name)) = quit_req {
            self.as_mut().set_quit_has_running_run(has_running);
            self.as_mut()
                .set_quit_running_backup_name(QString::from(&name));
            self.as_mut()
                .quit_confirmation_requested(has_running, QString::from(&name));
        }

        self.as_mut().poll_restore();

        if let Some((_, dest_id, outcome)) = maint_preview {
            self.as_mut().set_maintenance_preview_loading(false);
            match outcome {
                Ok(json) => self.as_mut().maintenance_preview_ready(
                    QString::from(&dest_id),
                    QString::from(&json),
                    QString::from(""),
                ),
                Err(err) => self.as_mut().maintenance_preview_ready(
                    QString::from(&dest_id),
                    QString::from(""),
                    QString::from(&err),
                ),
            }
        }
    }

    pub(super) fn report_manual_run_blocked(
        mut self: Pin<&mut Self>,
        backup_id: &str,
        backup_name: &str,
        unmet_text: Option<&str>,
        reason: BlockedReason,
    ) {
        if reason == BlockedReason::ConditionNotMet {
            let msg = localized_condition_override_message(backup_name, unmet_text);
            self.as_mut()
                .set_condition_override_backup_id(QString::from(backup_id));
            self.as_mut()
                .set_condition_override_backup_name(QString::from(backup_name));
            self.as_mut()
                .set_condition_override_message(QString::from(&msg));
            self.as_mut().condition_override_requested(
                QString::from(backup_id),
                QString::from(backup_name),
                QString::from(&msg),
            );
        } else {
            let msg = localized_manual_block_message(backup_name, reason);
            self.as_mut()
                .set_manual_run_blocked_message(QString::from(&msg));
            self.as_mut().announce(&Announcement {
                message: msg,
                assertive: true,
            });
        }
    }

    fn handle_pending_blocked(self: Pin<&mut Self>, backup_id: &str, reason: BlockedReason) {
        let (backup_name, unmet_text) = {
            let guard = shared_state().lock_unpoisoned();
            guard
                .state
                .as_ref()
                .and_then(|s| lookup_backup_summary(s, backup_id))
                .map_or_else(
                    || (backup_id.to_string(), None),
                    |b| (b.backup.name.clone(), localized_unmet_conditions(b)),
                )
        };
        self.report_manual_run_blocked(backup_id, &backup_name, unmet_text.as_deref(), reason);
    }

    fn set_unreachable_blocking_banner(
        mut self: Pin<&mut Self>,
        starting: bool,
        first_fetch: bool,
        last_state_at: Option<time::OffsetDateTime>,
    ) {
        if first_fetch && !starting {
            // The daemon runs; its first state is still on its way.
            self.as_mut().set_blocking_kind(QString::from(""));
            self.as_mut().set_blocking_message(QString::from(""));
        } else if starting {
            let text = i18n("Starting the background service…").to_string();
            self.as_mut()
                .set_blocking_kind(QString::from("daemon_starting"));
            self.as_mut().set_blocking_message(QString::from(&text));
        } else {
            self.as_mut()
                .set_blocking_kind(QString::from("daemon_unreachable"));
            let msg = format_blocking_message(
                &i18n("The background service is not running. Scheduled backups will not run.")
                    .to_string(),
                true,
                last_state_at,
                current_now(),
            );
            self.as_mut().set_blocking_message(QString::from(&msg));
        }
    }

    fn apply_unreachable_state(mut self: Pin<&mut Self>) {
        let (starting, first_fetch, last_state_at) = {
            let guard = shared_state().lock_unpoisoned();
            (
                guard.daemon_starting,
                guard.first_fetch_pending,
                guard.last_state_at,
            )
        };
        self.as_mut()
            .set_unreachable_blocking_banner(starting, first_fetch, last_state_at);
        if first_fetch && !starting {
            self.as_mut().set_overall_headline(QString::from(""));
            self.as_mut().set_overall_icon(QString::from(""));
            self.as_mut().set_overall_color_kind(QString::from("text"));
        } else if starting {
            let text = i18n("Starting the background service…").to_string();
            self.as_mut().set_overall_headline(QString::from(&text));
            self.as_mut().set_overall_icon(QString::from("state-sync"));
            self.as_mut().set_overall_color_kind(QString::from("text"));
        } else {
            self.as_mut()
                .set_overall_headline(QString::from(&daemon_unavailable_text()));
            self.as_mut().set_overall_icon(QString::from("state-error"));
            self.as_mut()
                .set_overall_color_kind(QString::from("negative"));
        }
        self.as_mut().sync_blocking_flags();
        self.as_mut().set_has_config_file(false);
        self.as_mut().set_daemon_version(QString::from(""));
        self.as_mut().set_daemon_build_commit(QString::from(""));
        self.as_mut().set_overall_subtitle(QString::from(""));
        self.as_mut().set_backups_have_attention(false);
        self.as_mut().set_destinations_have_attention(false);
        self.as_mut().set_has_unreachable_destination(false);
        self.as_mut().set_backups_count(0);
        self.as_mut().set_back_up_all_hint(QString::from(""));
        self.as_mut().set_global_paused(false);
        self.as_mut().set_global_paused_line(QString::from(""));
        self.as_mut().set_default_overdue_threshold(2);
        self.as_mut()
            .set_manual_only_hint_days(hint_days_for_qml(DEFAULT_MANUAL_ONLY_HINT_DAYS));
        self.as_mut().set_recovery_kit_reminder_months(0);
        self.as_mut().set_notif_on_error(true);
        self.as_mut().set_notif_on_warning(true);
        self.as_mut().set_notif_on_overdue(true);
        self.as_mut().set_notif_on_maintenance_failed(true);
        self.as_mut().rust_mut().notif_on_restic_update = false;
        self.as_mut().set_restic_offer_switch(false);
        self.as_mut().set_restic_offer_remove(false);
        self.as_mut().apply_active_mounts(&[]);
        self.as_mut().update_restic_offer();
        self.as_mut().models_updated();
    }

    /// Headline and subtitle after a progress update: they name the running backup's phase
    /// and percentage, which change without a new state.
    fn apply_overall_texts(mut self: Pin<&mut Self>) {
        let texts = {
            let guard = shared_state().lock_unpoisoned();
            guard
                .state
                .as_ref()
                .filter(|_| guard.daemon_reachable)
                .map(|s| (overall_headline(s), overall_subtitle(s)))
        };
        if let Some((headline, subtitle)) = texts {
            self.as_mut().set_overall_headline(QString::from(&headline));
            self.as_mut().set_overall_subtitle(QString::from(&subtitle));
        }
    }

    /// Hands `announcement` to the screen reader.
    pub(super) fn announce(self: Pin<&mut Self>, announcement: &Announcement) {
        self.announcement_requested(QString::from(&announcement.message), announcement.assertive);
    }

    pub(super) fn apply_active_mounts(
        mut self: Pin<&mut Self>,
        mounts: &[kestic_daemon::dbus_api::ActiveMountDto],
    ) {
        self.as_mut()
            .set_active_mount_count(i32::try_from(mounts.len()).unwrap_or(i32::MAX));
        let json = serde_json::to_string(mounts).unwrap_or_else(|_| "[]".to_string());
        self.as_mut().set_active_mounts_json(QString::from(&json));
        if mounts.is_empty() {
            self.as_mut().set_mount_just_succeeded(false);
        }
        let busy_dest = self.mount_busy_destination_id().to_string();
        if !busy_dest.is_empty() && !mounts.iter().any(|m| m.destination_id == busy_dest) {
            self.as_mut()
                .set_mount_busy_destination_id(QString::from(""));
        }
    }

    fn apply_restic_state(mut self: Pin<&mut Self>, state: &DaemonStateDto) {
        self.as_mut().set_restic_valid(state.restic_status.valid);
        self.as_mut().set_restic_version(QString::from(
            state.restic_status.version.as_deref().unwrap_or(""),
        ));
        self.as_mut().set_restic_binary_path(QString::from(
            state.restic_status.binary_path.as_deref().unwrap_or(""),
        ));
        let provider_kind = match &state.config.restic_provider {
            ResticProvider::Automatic => "automatic",
            ResticProvider::System => "system",
            ResticProvider::AppManaged => "app_managed",
            ResticProvider::Custom { .. } => "custom",
        };
        self.as_mut()
            .set_restic_provider_kind(QString::from(provider_kind));
        self.as_mut()
            .show_restic_section(&restic_section_view(&state.restic_status));
        let onboarding_restic_msg = if state.restic_status.valid {
            String::new()
        } else {
            onboarding_restic_version_message(
                state
                    .restic_status
                    .found_version
                    .as_deref()
                    .or(state.restic_status.version.as_deref())
                    .unwrap_or(""),
                &kestic_core::provider::MIN_RESTIC_VERSION.to_string(),
            )
        };
        self.as_mut()
            .set_onboarding_restic_message(QString::from(&onboarding_restic_msg));
        self.as_mut().update_restic_offer();
    }

    fn apply_blocking_and_overall(
        mut self: Pin<&mut Self>,
        state: &DaemonStateDto,
        reachable: bool,
        starting: bool,
        first_fetch: bool,
        last_state_at: Option<time::OffsetDateTime>,
    ) {
        // Blocking order: Daemon -> SecretStore -> restic
        if !reachable {
            self.as_mut()
                .set_unreachable_blocking_banner(starting, first_fetch, last_state_at);
        } else if let Some(b) = &state.blocking {
            self.as_mut()
                .set_blocking_kind(QString::from(b.kind.as_str()));
            let msg = format_blocking_message(
                &localized_blocking_message(state),
                false,
                last_state_at,
                current_now(),
            );
            self.as_mut().set_blocking_message(QString::from(&msg));
        } else {
            self.as_mut().set_blocking_kind(QString::from(""));
            self.as_mut().set_blocking_message(QString::from(""));
        }
        self.as_mut().sync_blocking_flags();

        let (o_headline, o_subtitle, o_icon, o_color) = overall_display_state(state, reachable);
        self.as_mut()
            .set_overall_headline(QString::from(&o_headline));
        self.as_mut()
            .set_overall_subtitle(QString::from(&o_subtitle));
        self.as_mut().set_overall_icon(QString::from(o_icon));
        self.as_mut().set_overall_color_kind(QString::from(o_color));
        self.as_mut()
            .set_backups_have_attention(state.overall.backups_have_attention);
        self.as_mut()
            .set_destinations_have_attention(state.overall.destinations_have_attention);
        self.as_mut().set_has_unreachable_destination(
            state.destinations.iter().any(|d| !d.availability.reachable),
        );
        self.as_mut()
            .set_backups_count(i32::try_from(state.backups.len()).unwrap_or(0));
    }

    fn apply_preferences_state(
        mut self: Pin<&mut Self>,
        state: &DaemonStateDto,
        now: time::OffsetDateTime,
    ) {
        // Same formatter as the per-backup card so banner and card show identical times.
        let global_paused_line = if state.overall.paused {
            format_pause_line(
                state.overall.paused_since_unix,
                state.overall.paused_until_unix,
                now,
            )
        } else {
            String::new()
        };
        self.as_mut().set_global_paused(state.overall.paused);
        self.as_mut()
            .set_global_paused_line(QString::from(&global_paused_line));
        self.as_mut().set_default_overdue_threshold(
            i32::try_from(state.config.default_overdue_threshold).unwrap_or(2),
        );
        self.as_mut()
            .set_manual_only_hint_days(hint_days_for_qml(state.config.manual_only_hint_days));
        self.as_mut().set_recovery_kit_reminder_months(
            i32::try_from(state.config.recovery_kit_reminder_months).unwrap_or(0),
        );
        self.as_mut()
            .set_notif_on_error(state.config.notifications.on_error);
        self.as_mut()
            .set_notif_on_warning(state.config.notifications.on_warning);
        self.as_mut()
            .set_notif_on_overdue(state.config.notifications.on_overdue);
        self.as_mut()
            .set_notif_on_maintenance_failed(state.config.notifications.on_maintenance_failed);
        self.as_mut().rust_mut().notif_on_restic_update =
            state.config.notifications.on_restic_update;
    }

    pub(super) fn apply_cached_state(mut self: Pin<&mut Self>) {
        let (reachable, state_opt, last_state_at, loading, starting, first_fetch) = {
            let guard = shared_state().lock_unpoisoned();
            (
                guard.daemon_reachable,
                guard.state.clone(),
                guard.last_state_at,
                !guard.daemon_reachable && (guard.daemon_starting || guard.first_fetch_pending),
                guard.daemon_starting,
                guard.first_fetch_pending,
            )
        };

        self.as_mut().set_daemon_reachable(reachable);
        self.as_mut().set_state_loading(loading);

        let Some(state) = state_opt.filter(|_| should_retain_cached_state(reachable, true)) else {
            self.as_mut().apply_unreachable_state();
            return;
        };
        let quit_waits =
            std::mem::take(&mut shared_state().lock_unpoisoned().quit_dialog_waits_for_state);
        if quit_waits {
            let (has_running, running_name) = running_backup(Some(&state));
            self.as_mut().set_quit_has_running_run(has_running);
            self.as_mut()
                .set_quit_running_backup_name(QString::from(&running_name));
        }

        let now = daemon_now(&state);
        self.as_mut().set_has_config_file(state.has_config_file);
        self.as_mut().apply_active_mounts(&state.active_mounts);
        self.as_mut().set_expert_mode(state.config.expert_mode);
        self.as_mut()
            .set_daemon_version(QString::from(&state.daemon_version));
        self.as_mut()
            .set_daemon_build_commit(QString::from(&state.daemon_build_commit));
        self.as_mut().apply_restic_state(&state);
        self.as_mut().apply_blocking_and_overall(
            &state,
            reachable,
            starting,
            first_fetch,
            last_state_at,
        );

        let said = self
            .as_mut()
            .rust_mut()
            .run_announcer
            .observe(&state.backups);
        let maintenance = self
            .as_mut()
            .rust_mut()
            .run_announcer
            .observe_maintenance(&state.destinations);
        for announcement in said.into_iter().chain(maintenance) {
            self.as_mut().announce(&announcement);
        }
        let hint = back_up_all_hint(&state);
        self.as_mut().set_back_up_all_hint(QString::from(&hint));
        self.as_mut().apply_preferences_state(&state, now);
        self.as_mut().models_updated();
    }

    pub(super) fn retry_start_daemon(mut self: Pin<&mut Self>) {
        start_daemon_in_background();
        self.as_mut().apply_cached_state();
    }

    pub(super) fn unlock_secret_store(self: Pin<&mut Self>) {
        // Whether the user unlocked shows in the state the daemon publishes.
        // The daemon waits for the user to answer the password prompt.
        self.call_daemon_with(
            Lane::slow("unlock-password-store"),
            |client| client.unlock_secret_store().unwrap_or(false),
            |_| false,
            |app, outcome| {
                request_refresh();
                let action = if matches!(outcome, Ok(true)) {
                    shared_state().lock_unpoisoned().blocked_action.take()
                } else {
                    None
                };
                if let Some(action) = action {
                    app.resume_blocked_action(action);
                }
            },
        );
    }

    fn resume_blocked_action(self: Pin<&mut Self>, action: BlockedAction) {
        match action {
            BlockedAction::StartBackup {
                backup_id,
                override_conditions: false,
            } => self.start_backup(&QString::from(&backup_id)),
            BlockedAction::StartBackup {
                backup_id,
                override_conditions: true,
            } => self.start_backup_override(&QString::from(&backup_id)),
            BlockedAction::StartAllBackups => self.start_all_backups(),
            BlockedAction::TestDestination {
                fields_json,
                mode,
                repo_pw,
                backend_secrets_json,
            } => {
                let pw = std::str::from_utf8(repo_pw.as_bytes()).unwrap_or_default();
                let backend =
                    std::str::from_utf8(backend_secrets_json.as_bytes()).unwrap_or_default();
                self.retry_test_destination(&fields_json, &mode, pw, backend);
            }
            BlockedAction::ActivateKit {
                dest_id,
                passphrase,
                replaces_key_id,
            } => {
                let pass = std::str::from_utf8(passphrase.as_bytes()).unwrap_or_default();
                self.retry_activate_recovery_kit(&dest_id, pass, &replaces_key_id);
            }
            BlockedAction::RemoveKey { dest_id, key_id } => {
                self.retry_remove_key(&dest_id, &key_id);
            }
        }
    }

    pub(super) fn window_active(self: Pin<&mut Self>, active: bool, page: &QString) {
        let page = page.to_string();
        let generation = WINDOW_GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
        // The daemon only notes the window; an activated window shows the state anew. Only the
        // newest state of the window counts: a call still queued when a newer one came is not
        // sent. A window that closes says so at once, ahead of calls still on their way.
        let lane = if active { Lane::window() } else { Lane::Alone };
        self.call_daemon(
            lane,
            move |client| {
                WINDOW_GENERATION.load(Ordering::SeqCst) == generation
                    && client.window_active(active, &page).is_ok()
            },
            move |_, _| {
                if active {
                    request_refresh();
                }
            },
        );
    }

    /// The window really closed: the daemon shows the hint that backups go on, the first time.
    /// The call is sent at once, ahead of calls still on their way, before the process ends.
    pub(super) fn window_closed(self: Pin<&mut Self>) {
        self.call_daemon(
            Lane::Alone,
            |client| client.window_closed().is_ok(),
            |_, _| {},
        );
    }

    pub(super) fn check_availability(self: Pin<&mut Self>, force: bool) {
        // The result of the check arrives with the state. A forced check probes every
        // destination and may take a while; other actions do not wait for it.
        self.call_daemon_with(
            Lane::slow("availability"),
            move |client| client.check_availability(force).is_ok(),
            |ok| *ok,
            |mut this, _| {
                this.as_mut().apply_cached_state();
                this.as_mut().availability_checked();
            },
        );
    }

    fn sync_blocking_flags(mut self: Pin<&mut Self>) {
        let blocking = self.blocking_kind().to_string();
        let usable = is_daemon_usable(*self.daemon_reachable(), &blocking);
        self.as_mut().set_daemon_usable(usable);
    }
}

/// Whether a backup runs according to `state`, and its name, for the quit dialog.
fn running_backup(state: Option<&kestic_daemon::dbus_api::DaemonStateDto>) -> (bool, String) {
    let active = state.and_then(|s| s.overall.active_run_progress.as_ref());
    (
        active.is_some(),
        active.map_or_default(|a| a.backup_name.clone()),
    )
}

/// The hint threshold as the `int` QML shows in the spin box.
fn hint_days_for_qml(days: u32) -> i32 {
    i32::try_from(days).unwrap_or(i32::MAX)
}

/// Whether the daemon can accept mutating actions (reachable and neither unreachable nor starting).
fn is_daemon_usable(daemon_reachable: bool, blocking_kind: &str) -> bool {
    daemon_reachable && blocking_kind != "daemon_unreachable" && blocking_kind != "daemon_starting"
}

/// Appends the localized «As of: %1» stale marker to `base` only when displaying stale cached
/// state (`stale == true`) and `last_state_at` is known.
fn format_blocking_message(
    base: &str,
    stale: bool,
    last_state_at: Option<time::OffsetDateTime>,
    now: time::OffsetDateTime,
) -> String {
    if !stale {
        return base.to_string();
    }
    match last_state_at {
        Some(ts) => {
            let marker = GuiText::AsOf.with_args(&[&format_relative_time(ts, now)]);
            GuiText::TwoParts.with_args(&[base, &marker])
        }
        None => base.to_string(),
    }
}

/// Computes overall headline, subtitle, icon, and colour for the Overview status header.
/// Enforces the status precedence ladder (`blocked > error > overdue > destination_problems >
/// warning`) on both reachable and cached states so a stale non-warning `overall.kind` never shows
/// `state-ok` next to a problem headline. When `!reachable`, frozen live running visuals
/// (`state-sync`, active run progress) are cleared while static cached status remains intact.
fn overall_display_state(
    state: &kestic_daemon::dbus_api::DaemonStateDto,
    reachable: bool,
) -> (String, String, &'static str, &'static str) {
    use kestic_daemon::dbus_api::OverallStatusKind;

    let mut counts = state
        .overall
        .counts(state.backups.len(), &state.destinations);
    let has_blocking = state.blocking.is_some();

    if reachable
        || (state.overall.kind != OverallStatusKind::Running
            && state.overall.active_run_progress.is_none())
    {
        counts.kind = effective_visual_kind(counts.kind, has_blocking, &counts);
        let (icon, color) = format_overall_visual(counts.kind);
        let active = state.overall.active_run_info();
        return (
            overall_headline_for(state, &counts, active.as_ref()),
            overall_subtitle_message(&counts, active.as_ref()).map_or_default(|m| tr(&m)),
            icon,
            color,
        );
    }

    counts.kind = if counts.kind == OverallStatusKind::Running {
        offline_running_fallback_kind(state, has_blocking, &counts)
    } else {
        effective_visual_kind(counts.kind, has_blocking, &counts)
    };
    let (icon, color) = format_overall_visual(counts.kind);
    let headline = overall_headline_for(state, &counts, None);
    let subtitle = overall_subtitle_message(&counts, None).map_or_default(|m| tr(&m));
    (headline, subtitle, icon, color)
}

fn effective_visual_kind(
    current: kestic_daemon::dbus_api::OverallStatusKind,
    has_blocking: bool,
    counts: &kestic_i18n::messages::OverallCounts,
) -> kestic_daemon::dbus_api::OverallStatusKind {
    use kestic_daemon::dbus_api::OverallStatusKind;

    if has_blocking {
        OverallStatusKind::Blocked
    } else if counts.failed > 0 {
        OverallStatusKind::Error
    } else if counts.overdue > 0 {
        OverallStatusKind::Overdue
    } else if counts.destination_problems > 0 || counts.warning > 0 {
        OverallStatusKind::Warning
    } else {
        current
    }
}

fn offline_running_fallback_kind(
    state: &kestic_daemon::dbus_api::DaemonStateDto,
    has_blocking: bool,
    counts: &kestic_i18n::messages::OverallCounts,
) -> kestic_daemon::dbus_api::OverallStatusKind {
    use kestic_daemon::dbus_api::OverallStatusKind;

    if has_blocking {
        OverallStatusKind::Blocked
    } else if counts.failed > 0 {
        OverallStatusKind::Error
    } else if counts.overdue > 0 {
        OverallStatusKind::Overdue
    } else if counts.destination_problems > 0 || counts.warning > 0 {
        OverallStatusKind::Warning
    } else if counts.waiting > 0 {
        OverallStatusKind::Pending
    } else if counts.paused {
        OverallStatusKind::Paused
    } else if !state.backups.is_empty()
        && state
            .backups
            .iter()
            .all(|b| b.last_success_at_unix.is_some())
    {
        OverallStatusKind::Ok
    } else {
        OverallStatusKind::NeverRun
    }
}

/// Whether cached state should remain readable when applying daemon state.
fn should_retain_cached_state(reachable: bool, has_cached_state: bool) -> bool {
    reachable || has_cached_state
}

impl crate::gui_helpers::GuiHelpersRust {
    pub(crate) fn tab_name_for_index(&self, idx: i32) -> QString {
        QString::from(match idx {
            1 => "backups",
            2 => "destinations",
            3 => "history",
            4 => "restore",
            _ => "overview",
        })
    }

    pub(crate) fn is_list_detail_tab(&self, tab: i32) -> bool {
        matches!(tab, 1..=4)
    }
}

#[cfg(test)]
mod tests;
