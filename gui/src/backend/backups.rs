// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Backup CRUD, manual backup execution/cancellation, and exclude-rule helpers
//! for [`super::qobject::KesticApp`].

use super::daemon_call::Lane;
use super::revisions::{
    CONFLICT_ANSWER, cached_backup_revision, is_conflict, record_own, sent_revision,
};
use super::{Finish, dbus_error_text, qobject};
use crate::backup::dto_builders::{
    build_new_backup, build_new_backup_with_excludes, clone_updated_backup_excludes,
    clone_updated_backup_retention, clone_updated_backup_source, json_or,
};
use crate::daemon_events::request_refresh;
use crate::destination::destination_input::build_destination;
use crate::i18n::{daemon_unavailable_text, i18n, not_found_text};
use crate::overview::announcements::{Announcement, refused_start};
use crate::state_cache::{
    BlockedAction, cached_destination_kind, lookup_backup_summary, shared_state,
};
use crate::status_texts::{
    localized_condition_override_message, localized_manual_block_message,
    localized_start_all_summary, localized_unmet_conditions,
};
use cxx_qt_lib::QString;
use kestic_core::config::AppConfig;
use kestic_core::model::{
    Backup, BackupId, DestinationId, ExcludeRules, RetentionPolicy, Schedule, Source,
};
use kestic_core::provider::{ResolvedRestic, resolved_from_report};
use kestic_core::restic::command_kinds::{
    CommandContext, CommandKind, redact_url_passwords, shell_environment, show_command,
    show_restore_commands, show_version_command,
};
use kestic_core::restic::quote_shell;
use kestic_core::schedule::scheduler::{TimezoneSpec, next_backup_slots};
use kestic_core::sync::LockUnpoisoned;
use kestic_daemon::dbus_api::{KesticClient, KesticDbusError};
use kestic_i18n::codes::RestoreOverwrite;
use kestic_i18n::codes::{BlockedReason, ErrorKind, ServiceErrorCode, SkipReason};
use std::env;
use std::path::PathBuf;
use std::pin::Pin;

const RETENTION_COMMAND_KINDS: [CommandKind; 1] = [CommandKind::ForgetPlan];
const BACKUP_TRANSPARENT_COMMAND_KINDS: [CommandKind; 3] = [
    CommandKind::Backup,
    CommandKind::ForgetPlan,
    CommandKind::ForgetSnapshots,
];

impl qobject::KesticApp {
    pub(super) fn start_backup(self: Pin<&mut Self>, backup_id: &QString) {
        shared_state().lock_unpoisoned().blocked_action = None;
        let b_id = backup_id.to_string();
        let unreached_id = b_id.clone();
        // A refused start is explained from the state as it is after the refusal.
        self.call_daemon_with(
            Lane::slow(&format!("start:{b_id}")),
            move |client| {
                let result = client.start_backup(&b_id);
                (b_id, result)
            },
            |(_, result)| result.is_err(),
            move |mut app, outcome| match outcome {
                Ok((_, Ok(_))) => {
                    app.as_mut()
                        .set_manual_run_blocked_message(QString::from(""));
                    app.finish_daemon_action(Ok(Ok::<_, zbus::Error>(())), Finish::Plain);
                }
                Ok((b_id, Err(err))) => app.handle_start_backup_error(&b_id, &err),
                Err(_) => {
                    let msg = daemon_unavailable_text();
                    app.as_mut().show_action_error(&msg);
                    app.show_refused_start(&unreached_id, &msg);
                }
            },
        );
    }

    /// Keeps a refused start on the page with the backup's name, as a toast alone would vanish,
    /// and announces it.
    fn show_refused_start(mut self: Pin<&mut Self>, b_id: &str, msg: &str) {
        let name = {
            let guard = shared_state().lock_unpoisoned();
            guard
                .state
                .as_ref()
                .and_then(|s| lookup_backup_summary(s, b_id))
                .map_or_else(|| b_id.to_string(), |b| b.backup.name.clone())
        };
        let refused = refused_start(&name, msg);
        self.as_mut()
            .set_manual_run_blocked_message(QString::from(&refused.message));
        self.as_mut().announce(&refused);
    }

    fn handle_start_backup_error(mut self: Pin<&mut Self>, b_id: &str, err: &zbus::Error) {
        let typed = KesticDbusError::from(err.clone());
        let is_blocked = typed.code() == ServiceErrorCode::ManualRunBlocked;
        let err_reason = typed.blocked_reason();
        self.as_mut().apply_cached_state();
        if !is_blocked {
            if typed.code() == ServiceErrorCode::SecretStoreLocked {
                shared_state().lock_unpoisoned().blocked_action =
                    Some(BlockedAction::StartBackup {
                        backup_id: b_id.to_string(),
                        override_conditions: false,
                    });
            }
            let msg = dbus_error_text(err);
            self.as_mut().show_action_error(&msg);
            self.show_refused_start(b_id, &msg);
            return;
        }
        {
            let mut guard = shared_state().lock_unpoisoned();
            // This call reports the block itself; the daemon's signal for it is not shown again.
            let shared = &mut *guard;
            for slot in [
                &mut shared.pending_blocked,
                &mut shared.blocked_after_refresh,
            ] {
                if slot
                    .as_ref()
                    .is_some_and(|(pending_id, _)| pending_id == b_id)
                {
                    *slot = None;
                }
            }
        }
        let (backup_name, reason_code, unmet_text) = {
            let guard = shared_state().lock_unpoisoned();
            let summary = guard
                .state
                .as_ref()
                .and_then(|s| lookup_backup_summary(s, b_id));
            // The reason the daemon gave comes first; the state explains the others.
            let code = match (err_reason, summary) {
                (Some(reason), _) => reason,
                (None, Some(b)) => b.availability.blocked_reason.unwrap_or({
                    if b.has_unmet_run_condition {
                        BlockedReason::ConditionNotMet
                    } else {
                        BlockedReason::DestinationUnreachable
                    }
                }),
                (None, None) => BlockedReason::DestinationUnreachable,
            };
            match summary {
                Some(b) => (b.backup.name.clone(), code, localized_unmet_conditions(b)),
                None => (b_id.to_string(), code, None),
            }
        };
        if reason_code == BlockedReason::ConditionNotMet {
            let msg = localized_condition_override_message(&backup_name, unmet_text.as_deref());
            self.as_mut()
                .set_condition_override_backup_id(QString::from(b_id));
            self.as_mut()
                .set_condition_override_backup_name(QString::from(&backup_name));
            self.as_mut()
                .set_condition_override_message(QString::from(&msg));
            self.as_mut().condition_override_requested(
                QString::from(b_id),
                QString::from(&backup_name),
                QString::from(&msg),
            );
        } else {
            let msg = localized_manual_block_message(&backup_name, reason_code);
            self.as_mut()
                .set_manual_run_blocked_message(QString::from(&msg));
            self.as_mut().announce(&Announcement {
                message: msg,
                assertive: true,
            });
        }
    }

    pub(super) fn start_backup_override(self: Pin<&mut Self>, backup_id: &QString) {
        shared_state().lock_unpoisoned().blocked_action = None;
        let b_id = backup_id.to_string();
        let blocked_id = b_id.clone();
        self.call_daemon(
            Lane::slow(&format!("start:{b_id}")),
            move |client| client.start_backup_override(&b_id),
            move |mut app, result| {
                if matches!(result, Ok(Ok(_))) {
                    app.as_mut()
                        .set_condition_override_backup_id(QString::from(""));
                    app.as_mut()
                        .set_condition_override_backup_name(QString::from(""));
                    app.as_mut()
                        .set_condition_override_message(QString::from(""));
                } else if let Ok(Err(err)) = &result
                    && KesticDbusError::from(err.clone()).code()
                        == ServiceErrorCode::SecretStoreLocked
                {
                    shared_state().lock_unpoisoned().blocked_action =
                        Some(BlockedAction::StartBackup {
                            backup_id: blocked_id,
                            override_conditions: true,
                        });
                }
                app.finish_daemon_action(result, Finish::NotifyOnError);
            },
        );
    }

    pub(super) fn start_all_backups(self: Pin<&mut Self>) {
        shared_state().lock_unpoisoned().blocked_action = None;
        self.call_daemon(
            Lane::slow("start-all"),
            |client| client.start_all_backups(),
            |mut app, result| match result {
                Ok(Ok(res)) => {
                    if res.skipped.iter().any(|s| {
                        s.reason == SkipReason::Error
                            && s.error_kind == Some(ErrorKind::SecretStoreLocked)
                    }) {
                        shared_state().lock_unpoisoned().blocked_action =
                            Some(BlockedAction::StartAllBackups);
                    }
                    let msg = localized_start_all_summary(&res).unwrap_or_default();
                    app.as_mut()
                        .set_start_all_skipped_message(QString::from(&msg));
                    if !msg.is_empty() {
                        app.as_mut().passive_notification(QString::from(&msg));
                    }
                    request_refresh();
                }
                Ok(Err(err)) => {
                    if err.code() == ServiceErrorCode::SecretStoreLocked {
                        shared_state().lock_unpoisoned().blocked_action =
                            Some(BlockedAction::StartAllBackups);
                    }
                    app.as_mut()
                        .passive_notification(QString::from(&dbus_error_text(&err)));
                }
                Err(_) => app
                    .as_mut()
                    .passive_notification(QString::from(&daemon_unavailable_text())),
            },
        );
    }

    pub(super) fn dismiss_start_all_skipped(mut self: Pin<&mut Self>) {
        self.as_mut()
            .set_start_all_skipped_message(QString::from(""));
    }

    pub(super) fn cancel_run(self: Pin<&mut Self>, run_id: &QString) {
        let run_id = run_id.to_string();
        // A run that ended meanwhile cannot be cancelled any more; the state shows how it ended.
        self.call_daemon(
            Lane::Alone,
            move |client| client.cancel_run(&run_id).is_ok(),
            |_, _| request_refresh(),
        );
    }

    pub(super) fn dismiss_manual_run_blocked(mut self: Pin<&mut Self>) {
        self.as_mut()
            .set_manual_run_blocked_message(QString::from(""));
    }

    pub(super) fn add_backup(
        self: Pin<&mut Self>,
        name: &QString,
        source_path: &QString,
        dest_id: &QString,
        excludes_text: &QString,
    ) -> i32 {
        let (name, src_str, dest_id, excludes) = (
            name.to_string(),
            source_path.to_string(),
            dest_id.to_string(),
            excludes_text.to_string(),
        );
        self.request_daemon(
            Lane::slow("add-backup"),
            move |client| {
                let detected = client.detect_source(src_str.trim()).ok();
                build_new_backup(
                    &name,
                    &src_str,
                    &dest_id,
                    &excludes,
                    detected,
                    cached_destination_kind(&dest_id).as_ref(),
                )
                .map(|backup| client.add_backup(&backup))
            },
            |app, result| match app.finish_checked(result, Finish::Plain) {
                Some(id) => (true, id),
                None => (false, String::new()),
            },
        )
    }

    pub(super) fn onboarding_default_excludes_json(&self) -> QString {
        let home = std::env::var_os("HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let xdg_cfg = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from);
        let rules =
            kestic_core::excludes::onboarding_default_excludes(home.as_deref(), xdg_cfg.as_deref());
        QString::from(&json_or(&rules, "{}"))
    }

    pub(super) fn onboarding_next_backup_text(&self, backup_id: &QString) -> QString {
        let id = backup_id.to_string();
        let guard = crate::state_cache::shared_state().lock_unpoisoned();
        let Some(state) = guard.state.as_ref() else {
            return QString::default();
        };
        let now = crate::time_texts::daemon_now(state);
        let next_unix = state
            .backups
            .iter()
            .find(|b| b.backup.id.as_str() == id)
            .and_then(|b| b.next_scheduled_at_unix)
            .or_else(|| {
                next_backup_slots(
                    &Schedule::default_scheduled(),
                    now,
                    1,
                    &TimezoneSpec::System,
                )
                .into_iter()
                .next()
                .map(|dt| dt.unix_timestamp())
            });
        QString::from(&crate::time_texts::format_next_backup_unix(next_unix, now))
    }

    pub(super) fn add_backup_with_excludes(
        mut self: Pin<&mut Self>,
        name: &QString,
        source_path: &QString,
        dest_id: &QString,
        excludes_json: &QString,
    ) -> i32 {
        let excludes: ExcludeRules = match serde_json::from_str(&excludes_json.to_string()) {
            Ok(rules) => rules,
            Err(err) => {
                self.as_mut()
                    .set_last_action_error(QString::from(&err.to_string()));
                return 0;
            }
        };
        let (name, src_str, dest_id) = (
            name.to_string(),
            source_path.to_string(),
            dest_id.to_string(),
        );
        self.request_daemon(
            Lane::slow("add-backup"),
            move |client| {
                let detected = client.detect_source(src_str.trim()).ok();
                build_new_backup_with_excludes(
                    &name,
                    &src_str,
                    &dest_id,
                    excludes,
                    detected,
                    cached_destination_kind(&dest_id).as_ref(),
                )
                .map(|backup| client.add_backup(&backup))
            },
            |app, result| match app.finish_checked(result, Finish::Plain) {
                Some(id) => (true, id),
                None => (false, String::new()),
            },
        )
    }

    pub(super) fn update_backup_excludes(
        mut self: Pin<&mut Self>,
        backup_id: &QString,
        excludes_json: &QString,
        revision: &QString,
    ) -> i32 {
        let Some(existing) = self.as_mut().existing_backup_or_err(&backup_id.to_string()) else {
            return 0;
        };
        let Some(excludes) = self
            .as_mut()
            .parse_json_or_err::<ExcludeRules>(excludes_json)
        else {
            return 0;
        };
        self.save_backup_edit(existing.id, revision.to_string(), move |backup, _| {
            clone_updated_backup_excludes(backup, excludes)
        })
    }

    pub(super) fn add_exclude_folder_to_backup(
        mut self: Pin<&mut Self>,
        backup_id: &QString,
        folder_rule: &QString,
        revision: &QString,
    ) -> i32 {
        let Some(existing) = self.as_mut().existing_backup_or_err(&backup_id.to_string()) else {
            return 0;
        };
        let rule = folder_rule.to_string().trim().to_string();
        if rule.is_empty() {
            return 0;
        }
        self.save_backup_edit(existing.id, revision.to_string(), move |backup, _| {
            let mut excludes = backup.excludes.clone();
            if !excludes.folders.contains(&rule) {
                excludes.folders.push(rule);
            }
            clone_updated_backup_excludes(backup, excludes)
        })
    }

    pub(super) fn update_backup_retention(
        mut self: Pin<&mut Self>,
        backup_id: &QString,
        retention_json: &QString,
        revision: &QString,
    ) -> i32 {
        let Some(existing) = self.as_mut().existing_backup_or_err(&backup_id.to_string()) else {
            return 0;
        };
        let Some(retention) = self
            .as_mut()
            .parse_json_or_err::<RetentionPolicy>(retention_json)
        else {
            return 0;
        };
        self.save_backup_edit(existing.id, revision.to_string(), move |backup, _| {
            clone_updated_backup_retention(backup, retention)
        })
    }

    pub(super) fn update_backup_source(
        mut self: Pin<&mut Self>,
        backup_id: &QString,
        source_path: &QString,
        revision: &QString,
    ) -> i32 {
        let Some(existing) = self.as_mut().existing_backup_or_err(&backup_id.to_string()) else {
            return 0;
        };
        let trimmed = source_path.to_string().trim().to_string();
        self.save_backup_edit(existing.id, revision.to_string(), move |backup, client| {
            let source = client
                .detect_source(&trimmed)
                .unwrap_or_else(|_| kestic_core::model::Source::folder(PathBuf::from(&trimmed)));
            clone_updated_backup_source(backup, source)
        })
    }

    /// Saves an edit of the backup `backup_id` (an editor page's «Save»); returns the request id.
    /// `edit` makes the edited backup off the Qt thread, from the backup and its destination as
    /// the daemon has them now: after the earlier calls about the same backup, which run first on
    /// its lane, so an edit never undoes one the user made before it. `revision` is the one the
    /// page opened with: a change made elsewhere since then ends in `Conflict` (answer
    /// [`CONFLICT_ANSWER`]); a successful save answers with the new revision.
    pub(super) fn save_backup_edit(
        self: Pin<&mut Self>,
        backup_id: BackupId,
        revision: String,
        edit: impl FnOnce(&Backup, &KesticClient) -> Result<Backup, String> + Send + 'static,
    ) -> i32 {
        self.request_daemon(
            Lane::backup(backup_id.as_str()),
            move |client| {
                let state = match client.get_state() {
                    Ok(state) => state,
                    Err(err) => return Err(dbus_error_text(&err)),
                };
                let Some(backup) = state.config.backup(&backup_id) else {
                    return Err(not_found_text());
                };
                let current = state
                    .backups
                    .iter()
                    .find(|b| b.backup.id == backup_id)
                    .map_or("", |b| b.revision.as_str());
                let sent = sent_revision(&revision, current);
                edit(backup, client).map(|updated| {
                    let saved = client.update_backup(&updated, &sent);
                    if let Ok(new_revision) = &saved {
                        record_own(&sent, new_revision);
                    }
                    saved
                })
            },
            |app, result| {
                if is_conflict(&result) {
                    return (false, CONFLICT_ANSWER.to_string());
                }
                match app.finish_checked(result, Finish::Plain) {
                    Some(new_revision) => (true, new_revision),
                    None => (false, String::new()),
                }
            },
        )
    }

    pub(super) fn backup_revision(&self, backup_id: &QString) -> QString {
        QString::from(&cached_backup_revision(&backup_id.to_string()))
    }

    pub(super) fn rename_backup(
        self: Pin<&mut Self>,
        backup_id: &QString,
        new_name: &QString,
    ) -> i32 {
        let (b_id, name) = (backup_id.to_string(), new_name.to_string());
        self.request_daemon(
            Lane::backup(&b_id),
            move |client| client.rename_backup(&b_id, &name),
            |app, result| {
                (
                    app.finish_daemon_action(result, Finish::Plain).is_some(),
                    String::new(),
                )
            },
        )
    }

    pub(super) fn reassign_backup(
        self: Pin<&mut Self>,
        backup_id: &QString,
        new_dest_id: &QString,
    ) -> i32 {
        let (b_id, dest_id) = (backup_id.to_string(), new_dest_id.to_string());
        self.request_daemon(
            Lane::backup(&b_id),
            move |client| client.reassign_backup(&b_id, &dest_id),
            |app, result| {
                (
                    app.finish_daemon_action(result, Finish::Plain).is_some(),
                    String::new(),
                )
            },
        )
    }

    pub(super) fn remove_backup(self: Pin<&mut Self>, backup_id: &QString) -> i32 {
        let b_id = backup_id.to_string();
        self.request_daemon(
            Lane::backup(&b_id),
            move |client| client.remove_backup(&b_id),
            |app, result| {
                (
                    app.finish_daemon_action(result, Finish::Plain).is_some(),
                    String::new(),
                )
            },
        )
    }

    pub(super) fn add_exclude_path_to_backup(
        self: Pin<&mut Self>,
        backup_id: &QString,
        path: &QString,
    ) -> i32 {
        let id_str = backup_id.to_string();
        let trimmed = path.to_string().trim().to_string();
        if trimmed.is_empty() {
            return 0;
        }
        self.request_daemon(
            Lane::backup(&id_str),
            move |client| client.add_exclude_rule_for_item(&id_str, &trimmed),
            |mut app, result| {
                let ok = app
                    .as_mut()
                    .finish_daemon_action(result, Finish::Plain)
                    .is_some();
                if ok {
                    app.as_mut().passive_notification(QString::from(
                        &i18n("Exclude rule added").to_string(),
                    ));
                }
                (ok, String::new())
            },
        )
    }

    /// The commands of a backup run: the backup, then the retention that follows it — the plan
    /// and the removal of the snapshots it names.
    pub(super) fn get_backup_transparent_command(&self, backup_id: &QString) -> QString {
        let text = command_texts(
            &BACKUP_TRANSPARENT_COMMAND_KINDS,
            Some(backup_id),
            None,
            None,
        );
        if !text.is_empty() {
            return QString::from(&text);
        }
        with_cached_backup(backup_id, |config, backup| {
            let dest = config.destination(&backup.destination_id)?;
            let pw_assign = if dest.password_via_env {
                format!("RESTIC_PASSWORD=\"$(kestic secret get {})\"", dest.id)
            } else {
                format!(
                    "RESTIC_PASSWORD_COMMAND={}",
                    quote_shell(&format!("kestic secret get {}", dest.id))
                )
            };
            Some(format!(
                "{pw_assign} restic -r {} backup {}",
                quote_shell(&redact_url_passwords(&dest.kind.repository_uri())),
                quote_shell(&backup.source.path.to_string_lossy())
            ))
        })
    }

    /// The command(s) of `kind` (one or comma-separated [`CommandKind::name`]s) for a backup or a
    /// destination; empty when a kind, the backup or the destination is unknown.
    pub(super) fn get_command_text(
        &self,
        kind: &QString,
        backup_id: &QString,
        destination_id: &QString,
    ) -> QString {
        let Some(kinds) = parse_command_kinds(&kind.to_string()) else {
            return QString::default();
        };
        let backup = (!backup_id.is_empty()).then_some(backup_id);
        let destination = (!destination_id.is_empty()).then_some(destination_id);
        QString::from(&command_texts(&kinds, backup, destination, None))
    }

    /// The command(s) for a wizard summary, using either a saved `destination_id` or draft
    /// `fields_json` and an optional `backup_draft_json`.
    pub(super) fn get_wizard_command_text(
        &self,
        kinds: &QString,
        destination_id: &QString,
        fields_json: &QString,
        backup_draft_json: &QString,
    ) -> QString {
        let Some(kinds) = parse_command_kinds(&kinds.to_string()) else {
            return QString::default();
        };
        let draft: WizardBackupDraft = if backup_draft_json.is_empty() {
            WizardBackupDraft::default()
        } else {
            serde_json::from_str(&backup_draft_json.to_string()).unwrap_or_default()
        };
        QString::from(&wizard_command_texts(
            &kinds,
            &destination_id.to_string(),
            &fields_json.to_string(),
            &draft,
        ))
    }

    /// The restore commands for `destination_id`, `overwrite_mode` and `preview_required`.
    pub(super) fn get_restore_command_text(
        &self,
        destination_id: &QString,
        overwrite_mode: &QString,
        preview_required: bool,
    ) -> QString {
        let overwrite = match overwrite_mode.to_string().as_str() {
            "if-newer" | "if_newer" => RestoreOverwrite::IfNewer,
            "if-changed" | "if_changed" => RestoreOverwrite::IfChanged,
            "always" => RestoreOverwrite::Always,
            _ => RestoreOverwrite::Never,
        };
        let guard = shared_state().lock_unpoisoned();
        let Some(state) = guard.state.as_ref() else {
            return QString::default();
        };
        let Some(resolved) = Some(&state.restic_status)
            .filter(|status| status.valid)
            .and_then(|status| {
                resolved_from_report(status.binary_path.as_deref()?, status.version.as_deref()?)
            })
        else {
            return QString::default();
        };
        let Some(destination) = DestinationId::parse(destination_id.to_string())
            .ok()
            .and_then(|id| state.config.destination(&id))
        else {
            return QString::default();
        };
        let state_dir = kestic_core::backup::default_state_dir()
            .unwrap_or_else(|_| PathBuf::from("~/.local/state/kestic"));
        let exe = env::current_exe().unwrap_or_else(|_| PathBuf::from("kestic"));
        let ctx = CommandContext {
            destination,
            backup: None,
            resolved: &resolved,
            kestic_binary: &exe,
            state_dir: &state_dir,
        };
        QString::from(&show_restore_commands(&ctx, overwrite, preview_required))
    }

    /// The `export` lines for the destination `destination_id`; empty when it is unknown.
    pub(super) fn get_shell_environment(&self, destination_id: &QString) -> QString {
        let note = i18n("Paste into a new terminal session of its own.").to_string();
        let guard = shared_state().lock_unpoisoned();
        let text = guard.state.as_ref().and_then(|state| {
            let id = DestinationId::parse(destination_id.to_string()).ok()?;
            let destination = state.config.destination(&id)?;
            Some(shell_environment(destination, &note))
        });
        QString::from(&text.unwrap_or_default())
    }

    /// The dry-run forget plan for the retention policy `retention_json`, which may differ from
    /// the saved one; empty when the policy, the backup or restic is unknown.
    pub(super) fn get_retention_command_text(
        &self,
        backup_id: &QString,
        retention_json: &QString,
    ) -> QString {
        let Ok(retention) = serde_json::from_str::<RetentionPolicy>(&retention_json.to_string())
        else {
            return QString::default();
        };
        if retention.validate().is_err() {
            return QString::default();
        }
        QString::from(&command_texts(
            &RETENTION_COMMAND_KINDS,
            Some(backup_id),
            None,
            Some(retention),
        ))
    }

    pub(super) fn build_backup_config_toml_snippet(&self, backup_id: &QString) -> QString {
        with_cached_backup(backup_id, |_, backup| {
            Some(kestic_core::config::backup_toml_snippet(backup))
        })
    }
}

/// Text computed by `text` from the cached backup `backup_id`; empty when the state, the
/// backup or the text is missing.
fn with_cached_backup(
    backup_id: &QString,
    text: impl FnOnce(&AppConfig, &Backup) -> Option<String>,
) -> QString {
    let guard = shared_state().lock_unpoisoned();
    let found = guard.state.as_ref().and_then(|state| {
        let backup = BackupId::parse(backup_id.to_string())
            .ok()
            .and_then(|id| state.config.backup(&id))?;
        text(&state.config, backup)
    });
    QString::from(&found.unwrap_or_default())
}

fn parse_command_kinds(raw: &str) -> Option<Vec<CommandKind>> {
    let kinds: Vec<CommandKind> = raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(CommandKind::from_name)
        .collect::<Option<Vec<_>>>()?;
    (!kinds.is_empty()).then_some(kinds)
}

/// The commands of `kinds` for the cached backup `backup_id` or the destination
/// `destination_id`, one per line; empty when restic, the backup or the destination is unknown.
///
/// The restic is the one the daemon checked last: running `restic version` here would block the
/// window for as long as restic takes.
fn command_texts(
    kinds: &[CommandKind],
    backup_id: Option<&QString>,
    destination_id: Option<&QString>,
    retention: Option<RetentionPolicy>,
) -> String {
    let guard = shared_state().lock_unpoisoned();
    if kinds == [CommandKind::Version] {
        if let Some(state) = guard.state.as_ref() {
            if let Some(resolved) = Some(&state.restic_status)
                .filter(|status| status.valid)
                .and_then(|status| {
                    resolved_from_report(status.binary_path.as_deref()?, status.version.as_deref()?)
                })
            {
                return show_version_command(&resolved);
            }
            let binary = state
                .restic_status
                .binary_path
                .as_deref()
                .filter(|p| !p.is_empty())
                .unwrap_or("restic");
            return format!("{} version --json", quote_shell(binary));
        }
        return "restic version --json".to_string();
    }
    let Some(state) = guard.state.as_ref() else {
        return String::new();
    };
    let resolved = Some(&state.restic_status)
        .filter(|status| status.valid)
        .and_then(|status| {
            resolved_from_report(status.binary_path.as_deref()?, status.version.as_deref()?)
        });
    let Some(resolved) = resolved else {
        return String::new();
    };
    let backup_id_str = backup_id.map(QString::to_string);
    let dest_id_str = destination_id.map(QString::to_string);
    render_command_texts(
        &state.config,
        &resolved,
        kinds,
        backup_id_str.as_deref(),
        dest_id_str.as_deref(),
        retention,
    )
}

fn render_command_texts(
    config: &AppConfig,
    resolved: &ResolvedRestic,
    kinds: &[CommandKind],
    backup_id: Option<&str>,
    destination_id: Option<&str>,
    retention: Option<RetentionPolicy>,
) -> String {
    let backup = backup_id
        .and_then(|id| BackupId::parse(id).ok())
        .and_then(|id| config.backup(&id));
    let with_retention = backup.zip(retention).map(|(backup, retention)| Backup {
        retention,
        ..backup.clone()
    });
    let destination = match (backup, destination_id) {
        (Some(backup), _) => config.destination(&backup.destination_id),
        (None, Some(id)) => DestinationId::parse(id)
            .ok()
            .and_then(|id| config.destination(&id)),
        (None, None)
            if kinds
                .iter()
                .all(|k| matches!(k, CommandKind::Snapshots | CommandKind::Dump)) =>
        {
            config.destinations.first()
        }
        (None, None) => None,
    };
    let Some(destination) = destination else {
        return String::new();
    };
    let state_dir = kestic_core::backup::default_state_dir()
        .unwrap_or_else(|_| PathBuf::from("~/.local/state/kestic"));
    let exe = env::current_exe().unwrap_or_else(|_| PathBuf::from("kestic"));
    let effective_backup = with_retention.as_ref().or(backup).or_else(|| {
        kinds
            .contains(&CommandKind::ForgetPlan)
            .then(|| {
                config
                    .backups
                    .iter()
                    .find(|b| b.destination_id == destination.id)
            })
            .flatten()
    });
    let ctx = CommandContext {
        destination,
        backup: effective_backup,
        resolved,
        kestic_binary: &exe,
        state_dir: &state_dir,
    };
    kinds
        .iter()
        .filter_map(|kind| show_command(*kind, &ctx).ok())
        .collect::<Vec<_>>()
        .join("\n")
}

#[derive(Default, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct WizardBackupDraft {
    name: String,
    source_path: String,
    excludes_input: String,
    excludes_is_json: bool,
    one_file_system: bool,
}

fn wizard_command_texts(
    kinds: &[CommandKind],
    destination_id: &str,
    fields_json: &str,
    draft: &WizardBackupDraft,
) -> String {
    let guard = shared_state().lock_unpoisoned();
    let Some(state) = guard.state.as_ref() else {
        return String::new();
    };
    let Some(resolved) = Some(&state.restic_status)
        .filter(|status| status.valid)
        .and_then(|status| {
            resolved_from_report(status.binary_path.as_deref()?, status.version.as_deref()?)
        })
    else {
        return String::new();
    };
    wizard_command_texts_for(
        &state.config,
        &resolved,
        kinds,
        destination_id,
        fields_json,
        draft,
    )
}

fn wizard_command_texts_for(
    config: &AppConfig,
    resolved: &ResolvedRestic,
    kinds: &[CommandKind],
    destination_id: &str,
    fields_json: &str,
    draft: &WizardBackupDraft,
) -> String {
    let parsed_dest_id = (!destination_id.trim().is_empty())
        .then(|| DestinationId::parse(destination_id.trim()).ok())
        .flatten();
    let draft_dest = if !fields_json.trim().is_empty() {
        build_destination(
            parsed_dest_id.as_ref().map(DestinationId::as_str),
            fields_json,
        )
        .ok()
    } else {
        None
    };
    let destination = if let Some(draft) = draft_dest.as_ref() {
        Some(draft)
    } else {
        parsed_dest_id
            .as_ref()
            .and_then(|id| config.destination(id))
    };
    let Some(destination) = destination else {
        return String::new();
    };
    let draft_backup = if !draft.source_path.trim().is_empty() {
        let source = Source::folder(PathBuf::from(draft.source_path.trim()));
        let name = if draft.name.trim().is_empty() {
            "Backup"
        } else {
            draft.name.trim()
        };
        let mut backup = match Backup::new(name, source, destination.id.clone()) {
            Ok(b) => b,
            Err(_) => return String::new(),
        };
        backup.excludes = if draft.excludes_is_json {
            serde_json::from_str(draft.excludes_input.trim()).unwrap_or_default()
        } else {
            let mut rules = ExcludeRules::from_text(&draft.excludes_input);
            rules.one_file_system = draft.one_file_system;
            rules
        };
        Some(backup)
    } else {
        None
    };
    let state_dir = kestic_core::backup::default_state_dir()
        .unwrap_or_else(|_| PathBuf::from("~/.local/state/kestic"));
    let exe = env::current_exe().unwrap_or_else(|_| PathBuf::from("kestic"));
    let ctx = CommandContext {
        destination,
        backup: draft_backup.as_ref(),
        resolved,
        kestic_binary: &exe,
        state_dir: &state_dir,
    };
    kinds
        .iter()
        .filter_map(|kind| show_command(*kind, &ctx).ok())
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use kestic_core::config::AppConfig;

    #[test]
    fn ac_m6_49_1_wizard_command_texts_preserves_braced_excludes_and_one_file_system() {
        let config = AppConfig::default();
        let resolved = resolved_from_report("/usr/bin/restic", "0.18.0").expect("resolved restic");
        let fields = r#"{"kind":"local","name":"Wiz","location":"/tmp/wiz-repo"}"#;
        let braced = WizardBackupDraft {
            name: "Docs".into(),
            source_path: "/tmp/src".into(),
            excludes_input: "{*.tmp,*.bak}".into(),
            excludes_is_json: false,
            one_file_system: false,
        };
        let cmd = wizard_command_texts_for(
            &config,
            &resolved,
            &[CommandKind::Backup],
            "",
            fields,
            &braced,
        );
        assert!(
            cmd.contains("--exclude-file"),
            "(a) braced exclude pattern must not be dropped: {cmd}"
        );
        assert!(
            !cmd.contains("--one-file-system"),
            "(b) unchecked one_file_system must not emit --one-file-system: {cmd}"
        );

        let json_draft = WizardBackupDraft {
            name: "Docs".into(),
            source_path: "/tmp/src".into(),
            excludes_input: r#"{"lines":[],"one_file_system":false}"#.into(),
            excludes_is_json: true,
            one_file_system: false,
        };
        let cmd_json = wizard_command_texts_for(
            &config,
            &resolved,
            &[CommandKind::Backup],
            "",
            fields,
            &json_draft,
        );
        assert!(
            !cmd_json.contains("--one-file-system"),
            "(c) JSON excludes with one_file_system: false must not emit --one-file-system: {cmd_json}"
        );
    }

    #[test]
    fn ac_m6_49_1_retention_command_shows_only_dry_run_forget_plan() {
        use kestic_core::model::{Destination, DestinationKind, KeepCount};

        let mut config = AppConfig::default();
        let dest = Destination::new(
            "Local",
            DestinationKind::Local {
                path: PathBuf::from("/tmp/ret-repo"),
            },
        )
        .expect("local destination");
        let dest_id = dest.id.clone();
        config.destinations.push(dest);

        let mut backup = Backup::new("Docs", Source::folder(PathBuf::from("/tmp/src")), dest_id)
            .expect("backup");
        let backup_id = backup.id.as_str().to_string();
        backup.retention = RetentionPolicy {
            keep_daily: Some(KeepCount::Count(7)),
            ..RetentionPolicy::default()
        };
        config.backups.push(backup);

        let resolved = resolved_from_report("/usr/bin/restic", "0.18.0").expect("resolved restic");
        let draft_retention = RetentionPolicy {
            keep_last: Some(KeepCount::Count(2)),
            keep_daily: Some(KeepCount::Count(3)),
            ..RetentionPolicy::default()
        };

        let cmd = render_command_texts(
            &config,
            &resolved,
            &RETENTION_COMMAND_KINDS,
            Some(&backup_id),
            None,
            Some(draft_retention),
        );
        assert!(
            cmd.contains(" forget "),
            "(a) retention command must show forget plan: {cmd}"
        );
        assert!(
            cmd.contains("--dry-run --no-lock"),
            "(b) retention command must be dry-run without lock: {cmd}"
        );
        assert!(
            cmd.contains("--keep-last 2")
                && cmd.contains("--keep-daily 3")
                && !cmd.contains("--keep-daily 7"),
            "(b2) retention command must reflect draft policy rather than saved policy: {cmd}"
        );
        assert!(
            !cmd.contains("<snapshot-id>"),
            "(c) retention command must not show destructive forget <snapshot-id>: {cmd}"
        );
        assert_eq!(
            cmd.lines().count(),
            1,
            "(d) retention command must be a single line: {cmd}"
        );
    }

    #[test]
    fn ac_m6_49_1_backup_transparent_command_includes_backup_plan_and_forget_snapshots() {
        use kestic_core::model::{Destination, DestinationKind, KeepCount};

        let mut config = AppConfig::default();
        let dest = Destination::new(
            "Local",
            DestinationKind::Local {
                path: PathBuf::from("/tmp/bak-repo"),
            },
        )
        .expect("local destination");
        let dest_id = dest.id.clone();
        config.destinations.push(dest);

        let mut backup = Backup::new("Docs", Source::folder(PathBuf::from("/tmp/src")), dest_id)
            .expect("backup");
        let backup_id = backup.id.as_str().to_string();
        backup.retention = RetentionPolicy {
            keep_daily: Some(KeepCount::Count(7)),
            ..RetentionPolicy::default()
        };
        config.backups.push(backup);

        let resolved = resolved_from_report("/usr/bin/restic", "0.18.0").expect("resolved restic");
        let cmd = render_command_texts(
            &config,
            &resolved,
            &BACKUP_TRANSPARENT_COMMAND_KINDS,
            Some(&backup_id),
            None,
            None,
        );
        let lines: Vec<&str> = cmd.lines().collect();
        assert_eq!(
            lines.len(),
            3,
            "(a) backup transparent command must emit 3 lines (backup, forget plan, forget snapshots): {cmd}"
        );
        assert!(
            lines[0].contains(" backup "),
            "(b) first line must be backup: {}",
            lines[0]
        );
        assert!(
            lines[1].contains(" forget ") && lines[1].contains("--dry-run --no-lock"),
            "(c) second line must be dry-run forget plan: {}",
            lines[1]
        );
        assert!(
            lines[2].contains(" forget ")
                && lines[2].contains("<snapshot-id>")
                && !lines[2].contains("--dry-run"),
            "(d) third line must be forget <snapshot-id> without --dry-run: {}",
            lines[2]
        );
    }
}
