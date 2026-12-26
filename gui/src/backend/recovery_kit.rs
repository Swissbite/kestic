// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Recovery kit management, key removal, kit reminders, and backup adoption
//! for [`super::qobject::KesticApp`].

use super::daemon_call::Lane;
use super::restore::configured_destination_ids;
use super::{Finish, dbus_error_text, qobject};
use crate::adopt::{
    DaemonClock, adopt_rows, adoption_progress, confirm_text, first_with_found_backups,
    found_backups_heading, orphaned_count, orphaned_text, summary_view,
};
use crate::daemon_events::request_refresh;
use crate::destination::destination_input::build_destination;
use crate::i18n::{daemon_unavailable_text, i18n, tr, tr_text};
use crate::state_cache::{
    BlockedAction, is_summary_kit_test_reminder_due, save_kit_hint_snoozes_now,
    save_kit_test_reminder_snoozes_now, shared_state,
};
use crate::time_texts::{GuiTimeFormat, cached_daemon_now, daemon_now};
use cxx_qt_lib::QString;
use kestic_core::destination::local::{NotALocalPath, local_path_from_dialog_url};
use kestic_core::keys::recovery_kit::{
    KitFileWrite, KitHint, KitHintSnoozes, KitTestReminderSnooze, KitTestReminderSnoozes,
    kit_created_date, kit_file_sources, kit_hint_snoozed, kit_lines, kit_test_reminder_snoozed,
    new_kit_passphrase, short_key_id, write_kit_file, write_kit_to_removable_drive,
};
use kestic_core::maintenance::current_local_hostname;
use kestic_core::model::{Destination, DestinationId, DestinationKind};
use kestic_core::secrets::SecretValue;
use kestic_core::sync::LockUnpoisoned;
use kestic_core::time_text::{DateLength, TimeFormat};
use kestic_daemon::dbus_api::{KesticDbusError, KitActivation};
use kestic_i18n::codes::{ConnectionTestCode, ErrorKind, ServiceErrorCode};
use kestic_i18n::messages::{self, Message};
use std::path::{Path, PathBuf};
use std::pin::Pin;

impl qobject::KesticApp {
    /// A new recovery passphrase from the operating system's random generator; empty, with the
    /// error shown, when the generator fails.
    pub(super) fn new_recovery_passphrase(self: Pin<&mut Self>) -> QString {
        match new_kit_passphrase() {
            Ok(passphrase) => QString::from(passphrase.as_str()),
            Err(err) => {
                self.show_action_error(&err.to_string());
                QString::default()
            }
        }
    }

    /// Activates the kit of `dest_id` the user confirmed as stored safely, replacing the kit
    /// `replaces_key_id` the page showed (its full ID, empty for a first kit). The answer is
    /// `active`, `active_old_kit_kept` (a renewal whose old key is still due for removal),
    /// `not_active` or `possibly_not_active`; the reason of a failure is the error line.
    pub(super) fn activate_recovery_kit(
        self: Pin<&mut Self>,
        dest_id: &QString,
        passphrase: &QString,
        replaces_key_id: &QString,
        allow_retry: bool,
    ) -> i32 {
        shared_state().lock_unpoisoned().blocked_action = None;
        let (dest_id, passphrase, replaces) = (
            dest_id.to_string(),
            passphrase.to_string(),
            replaces_key_id.to_string(),
        );
        let (blocked_dest, blocked_pw, blocked_replaces) =
            (dest_id.clone(), passphrase.clone(), replaces.clone());
        self.request_daemon(
            Lane::slow(&format!("recovery-kit:{dest_id}")),
            move |client| client.activate_kit(&dest_id, &passphrase, &replaces),
            move |mut app, result| {
                let (outcome, error, locked) = kit_activation_outcome(result);
                if allow_retry && locked {
                    shared_state().lock_unpoisoned().blocked_action =
                        Some(BlockedAction::ActivateKit {
                            dest_id: blocked_dest,
                            passphrase: SecretValue::from_str_secret(blocked_pw),
                            replaces_key_id: blocked_replaces,
                        });
                }
                app.as_mut().show_action_error(&error);
                (true, outcome.to_owned())
            },
        )
    }

    pub(super) fn retry_activate_recovery_kit(
        self: Pin<&mut Self>,
        dest_id: &str,
        passphrase: &str,
        replaces_key_id: &str,
    ) {
        let (dest_id, passphrase, replaces) = (
            dest_id.to_string(),
            passphrase.to_string(),
            replaces_key_id.to_string(),
        );
        let emit_dest = dest_id.clone();
        self.call_daemon(
            Lane::slow(&format!("recovery-kit:{dest_id}")),
            move |client| client.activate_kit(&dest_id, &passphrase, &replaces),
            move |mut app, result| {
                let (outcome, error, _) = kit_activation_outcome(result);
                app.as_mut().show_action_error(&error);
                app.as_mut().kit_activation_retried(
                    QString::from(&emit_dest),
                    QString::from(outcome),
                    QString::from(&error),
                );
            },
        );
    }

    /// Removes the key `dest_id` has recorded as due for removal (`key_id`, the full ID).
    pub(super) fn remove_key(self: Pin<&mut Self>, dest_id: &QString, key_id: &QString) -> i32 {
        shared_state().lock_unpoisoned().blocked_action = None;
        let (dest_id, key_id) = (dest_id.to_string(), key_id.to_string());
        let (blocked_dest, blocked_key) = (dest_id.clone(), key_id.clone());
        self.request_daemon(
            Lane::slow(&format!("recovery-kit:{dest_id}")),
            move |client| client.remove_key(&dest_id, &key_id),
            move |mut app, result| {
                if let Ok(Err(err)) = &result
                    && KesticDbusError::from(err.clone()).code()
                        == ServiceErrorCode::SecretStoreLocked
                {
                    shared_state().lock_unpoisoned().blocked_action =
                        Some(BlockedAction::RemoveKey {
                            dest_id: blocked_dest,
                            key_id: blocked_key,
                        });
                }
                let removed = app
                    .as_mut()
                    .finish_daemon_action(result, Finish::Plain)
                    .is_some();
                (removed, String::new())
            },
        )
    }

    pub(super) fn retry_remove_key(self: Pin<&mut Self>, dest_id: &str, key_id: &str) {
        let (dest_id, key_id) = (dest_id.to_string(), key_id.to_string());
        let emit_dest = dest_id.clone();
        self.call_daemon(
            Lane::slow(&format!("recovery-kit:{dest_id}")),
            move |client| client.remove_key(&dest_id, &key_id),
            move |mut app, result| {
                let removed = app
                    .as_mut()
                    .finish_daemon_action(result, Finish::Plain)
                    .is_some();
                let err = if removed {
                    QString::from("")
                } else {
                    app.last_action_error().clone()
                };
                app.as_mut()
                    .key_removal_retried(QString::from(&emit_dest), removed, err);
            },
        );
    }

    /// Snoozes the recovery kit test reminder of `dest_id` (bound to its active key ID) for 30 days.
    pub(super) fn put_off_kit_test_reminder(mut self: Pin<&mut Self>, dest_id: &QString) {
        let id = dest_id.to_string();
        let key_and_now = {
            let guard = shared_state().lock_unpoisoned();
            let Some(state) = guard.state.as_ref() else {
                return;
            };
            let key_id = state
                .destinations
                .iter()
                .find(|d| d.destination.id.as_str() == id)
                .and_then(|d| d.destination.recovery_kit_key().map(str::to_owned));
            key_id.map(|kid| (kid, daemon_now(state)))
        };
        let Some((key_id, now)) = key_and_now else {
            return;
        };
        shared_state()
            .lock_unpoisoned()
            .kit_test_reminder_snoozes
            .get_or_insert_with(KitTestReminderSnoozes::new)
            .insert(id, KitTestReminderSnooze { key_id, at: now });
        std::thread::spawn(save_kit_test_reminder_snoozes_now);
        self.as_mut().models_updated();
    }

    /// Verifies an entered recovery kit passphrase without storing it or saving it in `BlockedAction`.
    pub(super) fn test_recovery_kit(
        self: Pin<&mut Self>,
        dest_id: &QString,
        passphrase: &QString,
    ) -> i32 {
        let (dest_id, passphrase) = (dest_id.to_string(), passphrase.to_string());
        self.request_daemon_with(
            Lane::slow(&format!("test-kit:{dest_id}")),
            move |client| client.test_recovery_kit(&dest_id, &passphrase),
            |answer| {
                matches!(
                    answer,
                    Ok(dto) if dto.status == kestic_i18n::codes::TestRecoveryKitStatus::Matched
                )
            },
            |_, answer| {
                let reply = test_recovery_kit_reply(answer);
                (true, reply.to_string())
            },
        )
    }
}
/// The lines of the kit in the GUI language, one per line.
fn kit_text(name: &str, kind: &DestinationKind, passphrase: &str) -> String {
    kit_lines(name, kind, passphrase)
        .iter()
        .map(tr)
        .collect::<Vec<_>>()
        .join("\n")
}

fn cached_kit_file_sources(chosen_source: &str) -> Option<Vec<PathBuf>> {
    let guard = shared_state().lock_unpoisoned();
    guard
        .state
        .as_ref()
        .map(|state| kit_file_sources(&state.config.backups, chosen_source))
}

/// The kit status of `dest` for the kit page and the «Security» row.
fn kit_status_json(dest: &Destination) -> serde_json::Value {
    let created = dest
        .active_recovery_kit()
        .and_then(|a| a.created.as_deref())
        .and_then(kit_created_date)
        .map_or_default(|date| GuiTimeFormat.date(date, DateLength::Short));
    serde_json::json!({
        "has_kit": dest.has_recovery_kit(),
        "key_id": dest.recovery_kit_key().map_or_default(short_key_id),
        "full_key_id": dest.recovery_kit_key().unwrap_or_default(),
        "created": created,
        "pending_key_id": dest
            .pending_kit_removal()
            .map_or_default(|p| p.key_id.as_str().to_string()),
        "pending_short_key_id": dest
            .pending_kit_removal()
            .map_or_default(|p| short_key_id(p.key_id.as_str())),
    })
}

/// `f` applied to the cached destination `dest_id`, if the window knows it.
fn with_cached_destination<T>(dest_id: &str, f: impl FnOnce(&Destination) -> T) -> Option<T> {
    let id = DestinationId::parse(dest_id.to_owned()).ok()?;
    let guard = shared_state().lock_unpoisoned();
    guard.state.as_ref()?.config.destination(&id).map(f)
}

/// The reason shown under a kit that is not active. A failed key change has only a general
/// text, which says no more than the outcome message itself: then nothing.
fn kit_outcome_detail(err: &KesticDbusError) -> String {
    if matches!(err, KesticDbusError::KeyFlowFailed(_)) {
        String::new()
    } else {
        dbus_error_text(err)
    }
}

fn kit_activation_outcome(result: Result<KitActivation, String>) -> (&'static str, String, bool) {
    let (status, err) = match result {
        Ok(KitActivation::Active) => return ("active", String::new(), false),
        Ok(KitActivation::ActiveOldKitKept(err)) => ("active_old_kit_kept", err),
        Ok(KitActivation::NotActive(err)) => ("not_active", err),
        Ok(KitActivation::PossiblyNotActive(err)) => ("possibly_not_active", err),
        Err(_) => return ("possibly_not_active", daemon_unavailable_text(), false),
    };
    let locked = matches!(err, KesticDbusError::SecretStoreLocked(_));
    (status, kit_outcome_detail(&err), locked)
}

/// Why a listing of the daemon failed: the message of `kind`, or the daemon's own detail when
/// the kind is unknown; empty without a failure.
fn listing_error_text(kind: Option<ErrorKind>, detail: Option<&str>) -> String {
    crate::status_texts::listing_error_text(kind, detail).unwrap_or_default()
}

fn test_recovery_kit_reply(
    answer: Result<
        Result<kestic_daemon::dbus_api::TestRecoveryKitResultDto, KesticDbusError>,
        String,
    >,
) -> serde_json::Value {
    use kestic_i18n::codes::TestRecoveryKitStatus;

    match answer {
        Ok(Ok(dto)) => match dto.status {
            TestRecoveryKitStatus::Matched => serde_json::json!({
                "status": "matched",
                "message": i18n("This recovery kit opens the backups.").to_string(),
                "detail": "",
            }),
            TestRecoveryKitStatus::OtherKey => serde_json::json!({
                "status": "other_key",
                "message": i18n("This password opens the backups, but it belongs to a different key than your recovery kit.").to_string(),
                "detail": "",
            }),
            TestRecoveryKitStatus::WrongPassword => serde_json::json!({
                "status": "wrong_password",
                "message": i18n("This passphrase does not open the backups.").to_string(),
                "detail": "",
            }),
            TestRecoveryKitStatus::Error => serde_json::json!({
                "status": "error",
                "message": i18n("Could not test the recovery kit.").to_string(),
                "detail": listing_error_text(dto.error_kind, dto.error_detail.as_deref()),
            }),
        },
        Ok(Err(err)) => serde_json::json!({
            "status": "error",
            "message": dbus_error_text(&err),
            "detail": "",
        }),
        Err(_) => serde_json::json!({
            "status": "error",
            "message": daemon_unavailable_text(),
            "detail": "",
        }),
    }
}

impl qobject::KesticApp {
    /// The backups on destination `dest_id` that this computer has not set up, as
    /// `{"rows": [AdoptRow…], "orphanedText": "…", "errorText": "…"}` in the request's result.
    /// The orphaned line is left empty when the snapshots of the destination cannot be listed.
    /// The daemon state is fetched with the list, so the age of each snapshot is judged against
    /// the daemon's current time, not one that is days old.
    pub(super) fn adoptable_backups_json(self: Pin<&mut Self>, dest_id: &QString) -> i32 {
        let dest_id = dest_id.to_string();
        self.request_daemon_with(
            Lane::slow(&format!("adoptable:{dest_id}")),
            move |client| {
                let adoptable = client.list_adoptable_backups(&dest_id);
                let orphaned = adoptable
                    .as_ref()
                    .ok()
                    .filter(|dto| dto.error_kind.is_none())
                    .and_then(|_| client.list_destination_snapshots(&dest_id).ok())
                    .filter(|dto| dto.error_kind.is_none())
                    .map_or(0, |dto| orphaned_count(&dto));
                (adoptable, orphaned)
            },
            |_| true,
            |_, listed| {
                let (rows, orphaned, error) = match listed {
                    Ok((Ok(dto), orphaned)) => {
                        let clock = DaemonClock(cached_daemon_now());
                        let rows = adopt_rows(&dto, &current_local_hostname(), &clock);
                        (
                            rows,
                            orphaned,
                            listing_error_text(dto.error_kind, dto.error_detail.as_deref()),
                        )
                    }
                    Ok((Err(err), _)) => (Vec::new(), 0, dbus_error_text(&err)),
                    Err(_) => (Vec::new(), 0, daemon_unavailable_text()),
                };
                let ok = error.is_empty();
                let answer = serde_json::json!({
                    "rows": rows,
                    "orphanedText": orphaned_text(orphaned),
                    "errorText": error,
                });
                (ok, answer.to_string())
            },
        )
    }

    /// What the repository of destination `dest_id` holds, as a [`crate::adopt::SummaryView`] in
    /// the request's result. The maintenance line is read from the destination as the daemon
    /// saved it, fetched with the summary.
    pub(super) fn repository_summary_json(self: Pin<&mut Self>, dest_id: &QString) -> i32 {
        let dest_id = dest_id.to_string();
        self.request_daemon_with(
            Lane::slow(&format!("summary:{dest_id}")),
            move |client| {
                let summary = client.get_repository_summary(&dest_id);
                let maintenance = client.get_state().ok().and_then(|state| {
                    state
                        .config
                        .destinations
                        .into_iter()
                        .find(|d| d.id.as_str() == dest_id)
                        .map(|d| d.maintenance)
                });
                (summary, maintenance)
            },
            |_| false,
            |_, fetched| {
                let view = match fetched {
                    Ok((Ok(dto), maintenance)) => {
                        let error = listing_error_text(dto.error_kind, dto.error_detail.as_deref());
                        summary_view(Some(&dto), maintenance.as_ref(), error)
                    }
                    Ok((Err(err), maintenance)) => {
                        summary_view(None, maintenance.as_ref(), dbus_error_text(&err))
                    }
                    Err(_) => summary_view(None, None, daemon_unavailable_text()),
                };
                (true, serde_json::to_string(&view).unwrap_or_default())
            },
        )
    }

    /// The first configured destination, in config order, whose repository holds backups this
    /// computer has not set up, as `{"key": …, "destinationId": …, "heading": …, "complete": …}`
    /// in the request's result; `key` is [`Self::destination_ids_key`] of the destinations asked.
    /// ID and heading are empty when no destination has such backups, or when the one found was
    /// removed while the daemon was asked; `complete` is false when a destination asked, or the
    /// daemon, could not answer.
    pub(super) fn found_backups_json(self: Pin<&mut Self>) -> i32 {
        let ids = configured_destination_ids();
        let key = ids.join("\n");
        self.request_daemon_with(
            Lane::slow("found-backups"),
            move |client| first_with_found_backups(&ids, |id| client.list_adoptable_backups(id)),
            |_| false,
            move |_, found| {
                let (found, complete) =
                    found.map_or((None, false), |f| (f.destination_id, f.complete));
                let found = found.and_then(|id| {
                    with_cached_destination(&id, |d| found_backups_heading(&d.name))
                        .map(|heading| (id, heading))
                });
                let (id, heading) = found.unwrap_or_default();
                let answer = serde_json::json!({
                    "key": key,
                    "destinationId": id,
                    "heading": heading,
                    "complete": complete,
                });
                (true, answer.to_string())
            },
        )
    }

    /// Takes the backups `ids_json` (a JSON list of backup IDs) on destination `dest_id` over;
    /// the request's result is the ID of the run that does it, or why it could not start.
    /// Daemon state refreshes go through the serialized event loop so an earlier `GetState` on
    /// this worker lane can never overwrite a finished adoption run.
    pub(super) fn adopt_backups(
        self: Pin<&mut Self>,
        dest_id: &QString,
        ids_json: &QString,
    ) -> i32 {
        let dest_id = dest_id.to_string();
        let ids: Vec<String> = serde_json::from_str(&ids_json.to_string()).unwrap_or_default();
        self.request_daemon_with(
            Lane::slow(&format!("adopt:{dest_id}")),
            move |client| {
                let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
                client.adopt_backups(&dest_id, &ids)
            },
            |_| false,
            |_, started| {
                request_refresh();
                match started {
                    Ok(Ok(run_id)) => (true, run_id),
                    Ok(Err(err)) => (false, dbus_error_text(&err)),
                    Err(_) => (false, daemon_unavailable_text()),
                }
            },
        )
    }
}

/// Writes the kit text to `kestic-recovery-kit.txt` on the mounted removable drive `mount_point`
/// and returns structured JSON: `{"status": "saved" | "saved_in_source" | "error", "message": "…", "path": "…"}`.
fn save_kit_to_drive_reply(
    mount_point: &str,
    drive_name: &str,
    text: &str,
    sources: Option<&[PathBuf]>,
) -> serde_json::Value {
    let Some(sources) = sources else {
        return serde_json::json!({
            "status": "error",
            "message": tr(&Message::new(messages::KIT_FILE_SOURCES_UNKNOWN)),
            "path": "",
        });
    };
    let display_name = if drive_name.trim().is_empty() {
        mount_point
    } else {
        drive_name.trim()
    };
    match write_kit_to_removable_drive(Path::new(mount_point), text, sources) {
        Ok((path, KitFileWrite::Saved)) => serde_json::json!({
            "status": "saved",
            "message": tr(&Message::with_args(messages::KIT_DRIVE_SAVED, &[display_name])),
            "path": path.to_string_lossy(),
        }),
        Ok((path, KitFileWrite::SavedInsideBackupSource)) => serde_json::json!({
            "status": "saved_in_source",
            "message": tr(&Message::with_args(messages::KIT_DRIVE_SAVED_IN_SOURCE, &[display_name])),
            "path": path.to_string_lossy(),
        }),
        Err(err) => serde_json::json!({
            "status": "error",
            "message": tr(&err.message()),
            "path": "",
        }),
    }
}

/// Writes the kit text to the dialog URL and returns the structured JSON reply for QML:
/// `{"status": "saved" | "saved_in_source" | "error", "message": "…"}`.
fn save_kit_file_reply(url: &str, text: &str, sources: Option<&[PathBuf]>) -> serde_json::Value {
    let path = match local_path_from_dialog_url(url) {
        Ok(path) => path,
        Err(NotALocalPath(address)) => {
            return serde_json::json!({
                "status": "error",
                "message": tr_text(&ConnectionTestCode::NotALocalPath.text(&address)),
            });
        }
    };
    let Some(sources) = sources else {
        return serde_json::json!({
            "status": "error",
            "message": tr(&Message::new(messages::KIT_FILE_SOURCES_UNKNOWN)),
        });
    };
    match write_kit_file(&path, text, sources) {
        Ok(KitFileWrite::Saved) => serde_json::json!({
            "status": "saved",
            "message": "",
        }),
        Ok(outcome @ KitFileWrite::SavedInsideBackupSource) => serde_json::json!({
            "status": "saved_in_source",
            "message": outcome.warning().map_or_default(|m| tr(&m)),
        }),
        Err(err) => serde_json::json!({
            "status": "error",
            "message": tr(&err.message()),
        }),
    }
}

/// Formats `recovery_kit_last_tested_at_unix` as a short locale date in the local timezone
/// (empty when untested).
fn format_last_tested_date(unix: Option<i64>) -> String {
    unix.and_then(|ts| time::OffsetDateTime::from_unix_timestamp(ts).ok())
        .map_or_default(crate::time_texts::format_short_date)
}

impl crate::gui_helpers::GuiHelpersRust {
    /// The text of the recovery kit for the destination of the form fields (`fieldsJson()`),
    /// the same for the sheet on screen and the saved file.
    pub(crate) fn recovery_kit_text(&self, fields_json: &QString, passphrase: &QString) -> QString {
        match build_destination(None, &fields_json.to_string()) {
            Ok(dest) => QString::from(&kit_text(&dest.name, &dest.kind, &passphrase.to_string())),
            Err(_) => QString::default(),
        }
    }

    /// The text of the recovery kit for the saved destination `dest_id`.
    pub(crate) fn destination_kit_text(&self, dest_id: &QString, passphrase: &QString) -> QString {
        let text = with_cached_destination(&dest_id.to_string(), |dest| {
            kit_text(&dest.name, &dest.kind, &passphrase.to_string())
        });
        QString::from(&text.unwrap_or_default())
    }

    /// Writes the kit `text` to the file the save dialog chose (`file://` URL), checking against
    /// every saved backup source and `chosen_source` (the source of a backup still being set up,
    /// may be empty). Returns JSON `{"status": "saved" | "saved_in_source" | "error", "message": "…"}`.
    pub(crate) fn save_recovery_kit_file(
        &self,
        url: &QString,
        text: &QString,
        chosen_source: &QString,
    ) -> QString {
        // Without the daemon's state the backup sources are unknown, so we cannot warn reliably.
        let sources = cached_kit_file_sources(&chosen_source.to_string());
        let reply = save_kit_file_reply(&url.to_string(), &text.to_string(), sources.as_deref());
        QString::from(&reply.to_string())
    }

    /// Writes the kit `text` to `kestic-recovery-kit.txt` on the mounted removable drive
    /// `mount_point` with read-back verification, checking against every saved backup source and
    /// `chosen_source`. Returns JSON `{"status": "saved" | "saved_in_source" | "error", "message": "…", "path": "…"}`.
    pub(crate) fn save_recovery_kit_to_drive(
        &self,
        mount_point: &QString,
        drive_name: &QString,
        text: &QString,
        chosen_source: &QString,
    ) -> QString {
        let sources = cached_kit_file_sources(&chosen_source.to_string());
        let reply = save_kit_to_drive_reply(
            &mount_point.to_string(),
            &drive_name.to_string(),
            &text.to_string(),
            sources.as_deref(),
        );
        QString::from(&reply.to_string())
    }

    pub(crate) fn clear_blocked_kit_action(&self) {
        let mut guard = shared_state().lock_unpoisoned();
        if matches!(
            guard.blocked_action,
            Some(BlockedAction::ActivateKit { .. })
        ) {
            guard.blocked_action = None;
        }
    }

    /// The kit of `dest_id` as the kit page shows it, as JSON: `has_kit`, `key_id` (shortened),
    /// `created` (the short locale date, empty when unknown), `last_tested` (short locale date,
    /// empty when untested), `reminder_due`, `pending_key_id` (the full ID of a key due for
    /// removal, empty when there is none) and `pending_short_key_id` (that ID shortened).
    pub(crate) fn recovery_kit_status(&self, dest_id: &QString) -> QString {
        let guard = shared_state().lock_unpoisoned();
        let status = guard.state.as_ref().and_then(|state| {
            let summary = state
                .destinations
                .iter()
                .find(|d| d.destination.id.as_str() == dest_id.to_string())?;
            let now = daemon_now(state);
            let no_snoozes = KitTestReminderSnoozes::new();
            let snoozes = guard
                .kit_test_reminder_snoozes
                .as_ref()
                .unwrap_or(&no_snoozes);
            let due = is_summary_kit_test_reminder_due(state, summary, now);
            let snoozed = summary.destination.recovery_kit_key().is_some_and(|kid| {
                kit_test_reminder_snoozed(snoozes, summary.destination.id.as_str(), kid, now)
            });
            let last_tested = format_last_tested_date(summary.recovery_kit_last_tested_at_unix);
            let mut value = kit_status_json(&summary.destination);
            if let Some(obj) = value.as_object_mut() {
                obj.insert("last_tested".to_string(), serde_json::json!(last_tested));
                obj.insert(
                    "reminder_due".to_string(),
                    serde_json::json!(due && !snoozed),
                );
            }
            Some(value)
        });
        QString::from(
            &status
                .unwrap_or_else(|| serde_json::json!({"has_kit": false, "last_tested": "", "reminder_due": false}))
                .to_string(),
        )
    }

    /// Destinations whose periodic recovery kit test reminder is due and not snoozed.
    pub(crate) fn kit_test_reminders(&self) -> QString {
        let guard = shared_state().lock_unpoisoned();
        let Some(state) = guard.state.as_ref() else {
            return QString::from("[]");
        };
        let no_snoozes = KitTestReminderSnoozes::new();
        let snoozes = guard
            .kit_test_reminder_snoozes
            .as_ref()
            .unwrap_or(&no_snoozes);
        let now = daemon_now(state);
        let items: Vec<serde_json::Value> = state
            .destinations
            .iter()
            .filter(|d| is_summary_kit_test_reminder_due(state, d, now))
            .filter(|d| {
                d.destination.recovery_kit_key().is_some_and(|kid| {
                    !kit_test_reminder_snoozed(snoozes, d.destination.id.as_str(), kid, now)
                })
            })
            .map(|d| {
                serde_json::json!({
                    "id": d.destination.id.as_str(),
                    "name": d.destination.name,
                })
            })
            .collect();
        QString::from(&serde_json::Value::from(items).to_string())
    }

    /// The overview hints for destinations without a recovery kit, as a JSON list of `id`,
    /// `name` and `reason` (empty when the kit can be created now, otherwise why not). Hints put
    /// off with «Later» are left out until that time is over.
    pub(crate) fn missing_kits(&self) -> QString {
        let guard = shared_state().lock_unpoisoned();
        let Some(state) = guard.state.as_ref() else {
            return QString::from("[]");
        };
        let no_snoozes = KitHintSnoozes::new();
        let snoozes = guard.kit_hint_snoozes.as_ref().unwrap_or(&no_snoozes);
        let now = daemon_now(state);
        let hints: Vec<serde_json::Value> = state
            .destinations
            .iter()
            .filter(|d| !kit_hint_snoozed(snoozes, d.destination.id.as_str(), now))
            .filter_map(|d| {
                let reason = match d.kit_hint(state.secret_store_status.locked) {
                    KitHint::HasKit => return None,
                    KitHint::Missing => String::new(),
                    KitHint::Blocked(block) => tr(&block.message()),
                };
                Some(serde_json::json!({
                    "id": d.destination.id.as_str(),
                    "name": d.destination.name,
                    "reason": reason,
                }))
            })
            .collect();
        QString::from(&serde_json::Value::from(hints).to_string())
    }

    /// Puts off the overview hint of `dest_id` («Later» or ×) at once; the state directory is
    /// written in the background.
    pub(crate) fn put_off_kit_hint(&self, dest_id: &QString) {
        let now = cached_daemon_now();
        shared_state()
            .lock_unpoisoned()
            .kit_hint_snoozes
            .get_or_insert_with(KitHintSnoozes::new)
            .insert(dest_id.to_string(), now);
        std::thread::spawn(save_kit_hint_snoozes_now);
    }

    /// The configured destinations in their order, as one text that changes whenever one is
    /// added or removed.
    pub(crate) fn destination_ids_key(&self) -> QString {
        QString::from(configured_destination_ids().join("\n"))
    }

    /// The question in the confirmation of «Take Over» for `snapshot_count` snapshots.
    pub(crate) fn adopt_confirm_text(&self, snapshot_count: i32) -> QString {
        QString::from(&confirm_text(u64::try_from(snapshot_count).unwrap_or(0)))
    }

    /// Where the adoption run `run_id` on destination `dest_id` stands, as an
    /// [`crate::adopt::AdoptProgress`] in JSON; an empty `run_id` finds
    /// the adoption that runs on the destination, if any.
    pub(crate) fn adoption_progress_json(&self, dest_id: &QString, run_id: &QString) -> QString {
        let guard = shared_state().lock_unpoisoned();
        let runs = guard.state.as_ref().map_or(&[][..], |s| &s.recent_runs[..]);
        let progress = adoption_progress(runs, &dest_id.to_string(), &run_id.to_string());
        QString::from(&serde_json::to_string(&progress).unwrap_or_default())
    }
}

#[cfg(test)]
mod tests;
