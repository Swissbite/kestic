// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Destination CRUD, connection testing, password updates, unlocking and
//! taking backups over from a destination for [`super::qobject::KesticApp`].

use super::daemon_call::Lane;
use super::restore::configured_destination_ids;
use super::revisions::{
    CONFLICT_ANSWER, cached_destination_revision, is_conflict_reply, record_own, sent_revision,
};
use super::{Finish, dbus_error_text, qobject};
use crate::adopt::{
    DaemonClock, adopt_rows, adoption_progress, confirm_text, first_with_found_backups,
    found_backups_heading, orphaned_count, orphaned_text, summary_view,
};
use crate::backup::dto_builders::json_or;
use crate::daemon_events::request_refresh;
use crate::destination::destination_input::{
    self, DestinationInputError, build_destination, connection_test_input,
    connection_test_message_text, connection_test_outcome, destination_action_error_text,
    generic_credentials_error, generic_env_error, generic_url_error, rest_url_error,
    revision_of_fields,
};
use crate::i18n::{daemon_unavailable_text, i18n, i18np, tr, tr_text};
use crate::state_cache::{
    BlockedAction, is_summary_kit_test_reminder_due, save_kit_hint_snoozes_now,
    save_kit_test_reminder_snoozes_now, shared_state,
};
use crate::time_texts::{GuiTimeFormat, cached_daemon_now, daemon_now};
use cxx_qt::CxxQtType;
use cxx_qt_lib::QString;
use kestic_core::destination::generic;
use kestic_core::destination::local::{
    NotALocalPath, folder_dialog_start, local_path_from_dialog_url,
};
use kestic_core::destination::types::cards_ready_first;
use kestic_core::keys::recovery_kit::{
    KitFileWrite, KitHint, KitHintSnoozes, KitTestReminderSnooze, KitTestReminderSnoozes,
    kit_created_date, kit_file_sources, kit_hint_snoozed, kit_lines, kit_test_reminder_snoozed,
    new_kit_passphrase, short_key_id, write_kit_file, write_kit_to_removable_drive,
};
use kestic_core::maintenance::current_local_hostname;
use kestic_core::model::{Destination, DestinationId, DestinationKind};
use kestic_core::mount::current_home_dir;
use kestic_core::secrets::SecretValue;
use kestic_core::sync::LockUnpoisoned;
use kestic_core::time_text::{DateLength, TimeFormat};
use kestic_daemon::dbus_api::{
    BackendSecrets, ConnectionTestResultDto, KesticClient, KesticDbusError, KitActivation,
};
use kestic_i18n::codes::{
    ConnectionNoteCode, ConnectionTestCode, DestinationUpdateOutcome, EjectOutcome, ErrorKind,
    KeyFlowCode, ServiceErrorCode,
};
use kestic_i18n::messages::{self, Message};
use std::path::{Path, PathBuf};
use std::pin::Pin;

fn sftp_not_writable_override<T, E>(
    result: &Result<Result<T, E>, String>,
    is_sftp: bool,
) -> Option<String>
where
    E: Clone + Into<KesticDbusError>,
{
    if !is_sftp {
        return None;
    }
    let Ok(Err(err)) = result else {
        return None;
    };
    let dbus_err: KesticDbusError = err.clone().into();
    (dbus_err.code() == ServiceErrorCode::NotWritable)
        .then(|| destination_action_error_text(&dbus_err, true))
}

impl qobject::KesticApp {
    /// Cards of the wizard step «destination type», ready ones first, as
    /// `{"cards": [DestinationTypeCardStatus…], "error": "<text or empty>"}` in the request's
    /// result. The daemon checks the programs anew on every call («Check Again»).
    pub(super) fn destination_type_cards_json(self: Pin<&mut Self>) -> i32 {
        self.request_daemon_with(
            Lane::slow("destination-types"),
            KesticClient::list_destination_types,
            |_| false,
            |_, listed| {
                let (cards, error) = match listed {
                    Ok(Ok(types)) => (cards_ready_first(&types), String::new()),
                    Ok(Err(err)) => (Vec::new(), dbus_error_text(&err)),
                    Err(_) => (Vec::new(), daemon_unavailable_text()),
                };
                (
                    true,
                    serde_json::json!({ "cards": cards, "error": error }).to_string(),
                )
            },
        )
    }

    /// Mounted removable drives for the destination type «External Drive / USB», as
    /// `{"drives": [RemovableDriveDto…], "error": "<text or empty>"}` in the request's result;
    /// every call asks anew.
    pub(super) fn removable_drives_json(self: Pin<&mut Self>) -> i32 {
        self.request_daemon_with(
            Lane::slow("removable-drives"),
            KesticClient::list_removable_drives,
            |_| false,
            |_, listed| {
                let (drives, error) = match listed {
                    Ok(Ok(drives)) => (drives, String::new()),
                    Ok(Err(err)) => (Vec::new(), dbus_error_text(&err)),
                    Err(_) => (Vec::new(), daemon_unavailable_text()),
                };
                (
                    true,
                    serde_json::json!({ "drives": drives, "error": error }).to_string(),
                )
            },
        )
    }

    /// Folder chosen in the folder dialog as `{"path": "…", "error": "…"}`: a `file://` URL
    /// becomes its local path; a network address (e.g. `smb://…`) is rejected with a hint.
    pub(super) fn local_folder_from_url(&self, url: &QString) -> QString {
        let reply = match local_path_from_dialog_url(&url.to_string()) {
            Ok(path) => serde_json::json!({ "path": path.to_string_lossy(), "error": "" }),
            Err(NotALocalPath(address)) => serde_json::json!({
                "path": "",
                "error": tr_text(&ConnectionTestCode::NotALocalPath.text(&address)),
            }),
        };
        QString::from(&reply.to_string())
    }

    /// The folder a folder dialog opens at, as a `file://` URL: the folder in `current` (the
    /// value of the field the dialog fills) or its nearest existing parent, else the home folder.
    pub(super) fn folder_dialog_start(&self, current: &QString) -> QString {
        let home = current_home_dir().unwrap_or_else(|| PathBuf::from("/"));
        QString::from(&folder_dialog_start(&current.to_string(), &home))
    }

    /// Why the repository URL and the variables of the generic form are refused, in the GUI
    /// language, as `{"url": "<text or empty>", "env": "<text or empty>"}`; `env_json` holds the
    /// variables with the typed values of the secret ones, for the check of the credential
    /// variables an `azure:` or `gs:` destination needs.
    pub(super) fn generic_fields_errors(&self, url: &QString, env_json: &QString) -> QString {
        let text = |err: Option<DestinationInputError>| err.map_or_else(String::new, |e| e.text());
        let (url, env_json) = (url.to_string(), env_json.to_string());
        let env_error =
            generic_env_error(&env_json).or_else(|| generic_credentials_error(&url, &env_json));
        let reply = serde_json::json!({
            "url": text(generic_url_error(&url)),
            "env": text(env_error),
        });
        QString::from(&reply.to_string())
    }

    /// Why the address of the REST form is refused, in the GUI language; empty when it is
    /// accepted.
    pub(super) fn rest_url_error(&self, url: &QString) -> QString {
        QString::from(&rest_url_error(&url.to_string()).map_or_else(String::new, |e| e.text()))
    }

    /// Which S3 and SFTP fields of `fields_json` `core` accepts (JSON object of booleans).
    pub(super) fn destination_field_checks(&self, fields_json: &QString) -> QString {
        QString::from(&destination_input::field_checks(&fields_json.to_string()).to_string())
    }

    /// Whether «Geheim» starts switched on for a new variable named `name`.
    pub(super) fn env_var_secret_by_default(&self, name: &QString) -> bool {
        generic::secret_by_default(&name.to_string())
    }

    /// Tests the connection of the form's destination; the request succeeds when the
    /// destination is reachable, and the `connection_test_*` properties hold the result. Input
    /// the form already fails answers at once (request 0).
    pub(super) fn test_destination(
        mut self: Pin<&mut Self>,
        fields_json: &QString,
        mode: &QString,
        repo_pw: &QString,
        backend_secrets_json: &QString,
    ) -> i32 {
        shared_state().lock_unpoisoned().blocked_action = None;
        let fields = fields_json.to_string();
        let backend_json = backend_secrets_json.to_string();
        let (dest, backend) = match connection_test_input(&fields, &backend_json) {
            Ok(input) => input,
            Err(failed) => {
                self.as_mut().show_connection_test(&failed, &fields);
                return 0;
            }
        };
        let (mode, repo_pw) = (mode.to_string(), repo_pw.to_string());
        let (blocked_mode, blocked_pw) = (mode.clone(), repo_pw.clone());
        self.request_daemon_with(
            Lane::slow("connection-test"),
            move |client| client.test_destination_connection(&dest, &mode, &repo_pw, &backend),
            |_| false,
            move |app, answer| {
                let res = connection_test_outcome(answer);
                if res.error_kind == Some(ConnectionTestCode::SecretStoreLocked) {
                    shared_state().lock_unpoisoned().blocked_action =
                        Some(BlockedAction::TestDestination {
                            fields_json: fields.clone(),
                            mode: blocked_mode,
                            repo_pw: SecretValue::from_str_secret(blocked_pw),
                            backend_secrets_json: SecretValue::from_str_secret(backend_json),
                        });
                }
                app.show_connection_test(&res, &fields);
                (res.ok, String::new())
            },
        )
    }

    pub(super) fn retry_test_destination(
        self: Pin<&mut Self>,
        fields_json: &str,
        mode: &str,
        repo_pw: &str,
        backend_secrets_json: &str,
    ) {
        let Ok((dest, backend)) = connection_test_input(fields_json, backend_secrets_json) else {
            return;
        };
        let (fields, mode, repo_pw) = (
            fields_json.to_string(),
            mode.to_string(),
            repo_pw.to_string(),
        );
        self.call_daemon_with(
            Lane::slow("connection-test"),
            move |client| client.test_destination_connection(&dest, &mode, &repo_pw, &backend),
            |_| false,
            move |mut app, answer| {
                let res = connection_test_outcome(answer);
                app.as_mut().show_connection_test(&res, &fields);
                app.as_mut().connection_test_retried(res.ok);
            },
        );
    }

    /// Publishes the result `res` of the connection test of the form's `fields_json`.
    fn show_connection_test(
        mut self: Pin<&mut Self>,
        res: &ConnectionTestResultDto,
        fields_json: &str,
    ) {
        self.as_mut().set_connection_test_ok(res.ok);
        let (bucket, is_sftp) = match build_destination(None, fields_json).map(|d| d.kind) {
            Ok(DestinationKind::S3 { bucket, .. }) => (bucket, false),
            Ok(DestinationKind::Sftp { .. }) => (String::new(), true),
            _ => (String::new(), false),
        };
        // Notes without confirmation belong to the result line; the others need a confirmation.
        let (to_confirm, informational): (Vec<ConnectionNoteCode>, Vec<ConnectionNoteCode>) =
            res.notes.iter().partition(|n| n.needs_confirmation());
        let detected_mode_str = match res.detected_mode {
            Some(kestic_daemon::dbus_api::DetectedSetupMode::Init) => "init",
            Some(kestic_daemon::dbus_api::DetectedSetupMode::Connect) => "connect",
            None => "",
        };
        self.as_mut()
            .set_connection_test_detected_mode(QString::from(detected_mode_str));
        let headline = match (res.ok, res.detected_mode) {
            (true, Some(kestic_daemon::dbus_api::DetectedSetupMode::Init)) => {
                i18n("No backup here yet – Kestic will create a new one.").to_string()
            }
            (true, Some(kestic_daemon::dbus_api::DetectedSetupMode::Connect)) => {
                i18n("A backup already exists here – Kestic will connect it.").to_string()
            }
            _ => connection_test_message_text(res, is_sftp),
        };
        let mut lines = vec![headline];
        lines.extend(informational.iter().map(|n| tr(&n.message(&bucket))));
        self.as_mut()
            .set_connection_test_message(QString::from(&lines.join("\n")));
        self.as_mut().set_connection_test_error_kind(QString::from(
            res.error_kind.map_or("", |k| k.as_str()),
        ));
        let note = to_confirm
            .iter()
            .map(|n| tr(&n.message(&bucket)))
            .collect::<Vec<_>>()
            .join("\n");
        self.as_mut().set_connection_test_note(QString::from(&note));
        let host_key = res
            .host_key
            .as_ref()
            .and_then(|key| serde_json::to_string(key).ok())
            .unwrap_or_default();
        self.as_mut()
            .set_connection_test_host_key(QString::from(&host_key));
    }

    /// Trusts the SFTP host key the last connection test showed (`TrustHostKey`).
    pub(super) fn trust_host_key(self: Pin<&mut Self>, host_key_id: &QString) -> i32 {
        let key = host_key_id.to_string();
        self.request_daemon_ok(Lane::settings(), Finish::Plain, move |client| {
            client.trust_host_key(&key)
        })
    }

    /// Replaces the changed SFTP host key in Kestic's known_hosts with the one the last
    /// connection test showed (`ReplaceHostKey`).
    pub(super) fn replace_host_key(self: Pin<&mut Self>, host_key_id: &QString) -> i32 {
        let key = host_key_id.to_string();
        self.request_daemon_ok(Lane::settings(), Finish::Plain, move |client| {
            client.replace_host_key(&key)
        })
    }

    pub(super) fn clear_connection_test_error(mut self: Pin<&mut Self>) {
        self.as_mut()
            .set_connection_test_error_kind(QString::default());
    }

    fn parse_destination_and_secrets(
        mut self: Pin<&mut Self>,
        id: Option<&str>,
        fields_json: &QString,
        backend_secrets_json: &QString,
    ) -> Option<(Destination, BackendSecrets)> {
        let Some(dest) = self
            .as_mut()
            .ok_or_show(build_destination(id, &fields_json.to_string()))
        else {
            self.as_mut().clear_connection_test_error();
            return None;
        };
        let Some(backend) = self
            .as_mut()
            .ok_or_show(BackendSecrets::parse(&backend_secrets_json.to_string()))
        else {
            self.as_mut().clear_connection_test_error();
            return None;
        };
        Some((dest, backend))
    }

    fn finish_destination_mutation<T, E>(
        mut self: Pin<&mut Self>,
        result: Result<Result<T, E>, String>,
        is_sftp: bool,
    ) -> Option<T>
    where
        E: Clone + Into<KesticDbusError>,
    {
        let err_code = connection_test_code_from_dbus(&result);
        let sftp_err = sftp_not_writable_override(&result, is_sftp);
        let value = self.as_mut().finish_daemon_action(result, Finish::Plain);
        if value.is_none() {
            self.as_mut()
                .set_connection_test_error_kind(QString::from(err_code));
        }
        if let Some(msg) = sftp_err {
            self.as_mut().show_action_error(&msg);
        }
        self.as_mut().apply_cached_state();
        value
    }

    pub(super) fn add_destination(
        mut self: Pin<&mut Self>,
        fields_json: &QString,
        mode: &QString,
        repo_pw: &QString,
        backend_secrets_json: &QString,
    ) -> i32 {
        let Some((dest, backend)) =
            self.as_mut()
                .parse_destination_and_secrets(None, fields_json, backend_secrets_json)
        else {
            return 0;
        };
        let (mode, repo_pw) = (mode.to_string(), repo_pw.to_string());
        let is_sftp = matches!(dest.kind, DestinationKind::Sftp { .. });
        // The state is fetched before the answer: it holds the new destination (a backup added
        // next needs its kind) or shows a locked password store.
        self.request_daemon(
            Lane::slow("add-destination"),
            move |client| client.add_destination(&dest, &mode, &repo_pw, &backend),
            move |app, result| {
                let id = app.finish_destination_mutation(result, is_sftp);
                (id.is_some(), id.unwrap_or_default())
            },
        )
    }

    pub(super) fn connect_destination(
        mut self: Pin<&mut Self>,
        fields_json: &QString,
        repo_pw: &QString,
        backend_secrets_json: &QString,
        as_recovery_passphrase: bool,
    ) -> i32 {
        let Some((dest, backend)) =
            self.as_mut()
                .parse_destination_and_secrets(None, fields_json, backend_secrets_json)
        else {
            return 0;
        };
        let repo_pw = repo_pw.to_string();
        let is_sftp = matches!(dest.kind, DestinationKind::Sftp { .. });
        self.request_daemon(
            Lane::slow("connect-destination"),
            move |client| {
                client.connect_destination(&dest, &repo_pw, &backend, as_recovery_passphrase)
            },
            move |app, result| match app.finish_destination_mutation(result, is_sftp) {
                Some(res) => (true, json_or(&res, "{}")),
                None => (false, String::new()),
            },
        )
    }

    pub(super) fn remove_old_daily_key(
        self: Pin<&mut Self>,
        dest_id: &QString,
        key_id: &QString,
        removal_token: &QString,
    ) -> i32 {
        let (dest_id, key_id, removal_token) = (
            dest_id.to_string(),
            key_id.to_string(),
            removal_token.to_string(),
        );
        self.request_daemon_ok(
            Lane::slow(&format!("remove-old-daily-key:{dest_id}")),
            Finish::Plain,
            move |client| client.remove_old_daily_key(&dest_id, &key_id, &removal_token),
        )
    }

    pub(super) fn dismiss_old_daily_key_offer(
        self: Pin<&mut Self>,
        removal_token: &QString,
    ) -> i32 {
        let removal_token = removal_token.to_string();
        self.request_daemon_ok(
            Lane::slow("dismiss-old-daily-key-offer"),
            Finish::Plain,
            move |client| client.dismiss_old_daily_key_offer(&removal_token),
        )
    }

    pub(super) fn update_destination(
        mut self: Pin<&mut Self>,
        id: &QString,
        fields_json: &QString,
        mode: &QString,
        repo_pw: &QString,
        backend_secrets_json: &QString,
        verify_connection: bool,
    ) -> i32 {
        // The page adds the revision of its opening to the fields.
        let revision = revision_of_fields(&fields_json.to_string());
        let id_str = id.to_string();
        let Some((dest, backend)) = self.as_mut().parse_destination_and_secrets(
            Some(&id_str),
            fields_json,
            backend_secrets_json,
        ) else {
            return 0;
        };
        let (mode, repo_pw) = (mode.to_string(), repo_pw.to_string());
        let is_sftp = matches!(dest.kind, DestinationKind::Sftp { .. });
        self.request_daemon(
            Lane::slow(&format!("update-destination:{}", dest.id)),
            move |client| {
                let current = client
                    .get_state()
                    .ok()
                    .and_then(|s| {
                        s.destinations
                            .into_iter()
                            .find(|d| d.destination.id == dest.id)
                            .map(|d| d.revision)
                    })
                    .unwrap_or_default();
                let sent = sent_revision(&revision, &current);
                let saved = client.update_destination(
                    &dest,
                    &mode,
                    &repo_pw,
                    &backend,
                    verify_connection,
                    &sent,
                );
                if let Ok(result) = &saved
                    && update_refusal(result.outcome).is_none()
                {
                    record_own(&sent, &result.revision);
                }
                saved
            },
            move |mut app, result| {
                if is_conflict_reply(&result) {
                    app.as_mut().clear_connection_test_error();
                    return (false, CONFLICT_ANSWER.to_string());
                }
                let err_code = connection_test_code_from_dbus(&result);
                let sftp_err = sftp_not_writable_override(&result, is_sftp);
                let Some(result) = app.as_mut().finish_daemon_action(result, Finish::Plain) else {
                    app.as_mut()
                        .set_connection_test_error_kind(QString::from(err_code));
                    if let Some(msg) = sftp_err {
                        app.as_mut().show_action_error(&msg);
                    }
                    return (false, String::new());
                };
                match update_refusal(result.outcome) {
                    None => (true, result.revision),
                    Some(code) => {
                        // The edit page shows it like the connection test, with its action.
                        app.as_mut().show_action_error(&tr_text(&code.text("")));
                        app.as_mut()
                            .set_connection_test_error_kind(QString::from(code.as_str()));
                        (false, String::new())
                    }
                }
            },
        )
    }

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

    /// The text of the recovery kit for the destination of the form fields (`fieldsJson()`),
    /// the same for the sheet on screen and the saved file.
    pub(super) fn recovery_kit_text(&self, fields_json: &QString, passphrase: &QString) -> QString {
        match build_destination(None, &fields_json.to_string()) {
            Ok(dest) => QString::from(&kit_text(&dest.name, &dest.kind, &passphrase.to_string())),
            Err(_) => QString::default(),
        }
    }

    /// The text of the recovery kit for the saved destination `dest_id`.
    pub(super) fn destination_kit_text(&self, dest_id: &QString, passphrase: &QString) -> QString {
        let text = with_cached_destination(&dest_id.to_string(), |dest| {
            kit_text(&dest.name, &dest.kind, &passphrase.to_string())
        });
        QString::from(&text.unwrap_or_default())
    }

    /// Writes the kit `text` to the file the save dialog chose (`file://` URL), checking against
    /// every saved backup source and `chosen_source` (the source of a backup still being set up,
    /// may be empty). Returns JSON `{"status": "saved" | "saved_in_source" | "error", "message": "…"}`.
    pub(super) fn save_recovery_kit_file(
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
    pub(super) fn save_recovery_kit_to_drive(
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

    pub(super) fn clear_blocked_kit_action(&self) {
        let mut guard = shared_state().lock_unpoisoned();
        if matches!(
            guard.blocked_action,
            Some(BlockedAction::ActivateKit { .. })
        ) {
            guard.blocked_action = None;
        }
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

    /// The kit of `dest_id` as the kit page shows it, as JSON: `has_kit`, `key_id` (shortened),
    /// `created` (the short locale date, empty when unknown), `last_tested` (short locale date,
    /// empty when untested), `reminder_due`, `pending_key_id` (the full ID of a key due for
    /// removal, empty when there is none) and `pending_short_key_id` (that ID shortened).
    pub(super) fn recovery_kit_status(&self, dest_id: &QString) -> QString {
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
            let last_tested = summary
                .recovery_kit_last_tested_at_unix
                .and_then(|ts| time::OffsetDateTime::from_unix_timestamp(ts).ok())
                .and_then(|ts| {
                    let utc = ts.to_offset(time::UtcOffset::UTC);
                    let month = i8::try_from(u8::from(utc.month())).ok()?;
                    let day = i8::try_from(utc.day()).ok()?;
                    kestic_core::time_text::Date::new(i16::try_from(utc.year()).ok()?, month, day)
                        .ok()
                })
                .map_or_default(|date| GuiTimeFormat.date(date, DateLength::Short));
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
    pub(super) fn kit_test_reminders(&self) -> QString {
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

    /// The overview hints for destinations without a recovery kit, as a JSON list of `id`,
    /// `name` and `reason` (empty when the kit can be created now, otherwise why not). Hints put
    /// off with «Later» are left out until that time is over.
    pub(super) fn missing_kits(&self) -> QString {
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
    pub(super) fn put_off_kit_hint(&self, dest_id: &QString) {
        let now = cached_daemon_now();
        shared_state()
            .lock_unpoisoned()
            .kit_hint_snoozes
            .get_or_insert_with(KitHintSnoozes::new)
            .insert(dest_id.to_string(), now);
        std::thread::spawn(save_kit_hint_snoozes_now);
    }

    pub(super) fn destination_revision(&self, dest_id: &QString) -> QString {
        QString::from(&cached_destination_revision(&dest_id.to_string()))
    }

    pub(super) fn update_destination_password(
        self: Pin<&mut Self>,
        dest_id: &QString,
        new_pw: &QString,
    ) -> i32 {
        let (dest_id, new_pw) = (dest_id.to_string(), new_pw.to_string());
        self.request_daemon(
            Lane::slow(&format!("password:{dest_id}")),
            move |client| client.update_destination_password(&dest_id, &new_pw),
            |mut app, result| {
                let updated = app
                    .as_mut()
                    .finish_daemon_action(result, Finish::Plain)
                    .is_some();
                if updated {
                    app.as_mut().passive_notification(QString::from(
                        &i18n("Saved password updated").to_string(),
                    ));
                }
                (updated, String::new())
            },
        )
    }

    /// Changes the everyday repository password of `dest_id` via `ChangeRepositoryPassword`.
    /// Replies via `daemonCallDone(req, ok, result)`:
    /// - `(true, "changed")` on full success,
    /// - `(true, "old_key_kept")` when the new password is active & saved but the old key remains
    ///   in `daily_key_pending_removal`,
    /// - `(false, "<localized error>")` when no change took effect.
    pub(super) fn change_repository_password(
        self: Pin<&mut Self>,
        dest_id: &QString,
        new_pw: &QString,
    ) -> i32 {
        let (dest_id, new_pw) = (dest_id.to_string(), new_pw.to_string());
        self.request_daemon_with(
            Lane::slow(&format!("password:{dest_id}")),
            move |client| client.change_repository_password(&dest_id, &new_pw),
            |_| false,
            |mut app, result| match result {
                Ok(Ok(())) => {
                    request_refresh();
                    app.as_mut().show_action_error("");
                    (true, "changed".to_owned())
                }
                Ok(Err(err)) => {
                    let dbus_err = KesticDbusError::from(err);
                    let text = dbus_error_text(&dbus_err);
                    app.as_mut().show_action_error("");
                    if let KesticDbusError::KeyFlowFailed(ref code) = dbus_err
                        && KeyFlowCode::parse(code) == Some(KeyFlowCode::OldDailyKeyKept)
                    {
                        request_refresh();
                        return (true, "old_key_kept".to_owned());
                    }
                    (false, text)
                }
                Err(_) => {
                    let text = daemon_unavailable_text();
                    app.as_mut().show_action_error("");
                    (false, text)
                }
            },
        )
    }

    pub(super) fn remove_destination(self: Pin<&mut Self>, dest_id: &QString) -> i32 {
        let dest_id = dest_id.to_string();
        self.request_daemon_ok(
            Lane::slow(&format!("remove-destination:{dest_id}")),
            Finish::NotifyOnError,
            move |client| client.remove_destination(&dest_id),
        )
    }

    pub(super) fn unlock_destination(self: Pin<&mut Self>, dest_id: &QString) -> i32 {
        let dest_id = dest_id.to_string();
        // Removing the lock may take a while; other actions do not wait for it.
        self.request_daemon(
            Lane::slow(&format!("unlock:{dest_id}")),
            move |client| client.unlock_destination(&dest_id),
            |mut app, result| {
                let Some(count) = app
                    .as_mut()
                    .finish_daemon_action(result, Finish::NotifyOnError)
                else {
                    return (false, String::new());
                };
                let msg = if count == 0 {
                    i18n("No stale locks found.").to_string()
                } else {
                    i18np(
                        "%1 stale lock removed.",
                        "%1 stale locks removed.",
                        count,
                        &[],
                    )
                };
                app.as_mut().passive_notification(QString::from(&msg));
                (true, String::new())
            },
        )
    }

    pub(super) fn eject_destination(mut self: Pin<&mut Self>, dest_id: &QString) -> i32 {
        let dest_id = dest_id.to_string();
        let lane_key = format!("eject:{dest_id}");
        if self.as_ref().rust().in_flight_ejects.contains(&lane_key) {
            return 0;
        }
        self.as_mut()
            .rust_mut()
            .in_flight_ejects
            .insert(lane_key.clone());
        self.request_daemon(
            Lane::slow(&lane_key),
            move |client| client.eject_destination(&dest_id),
            move |mut app, result| {
                app.as_mut().rust_mut().in_flight_ejects.remove(&lane_key);
                let Some(dto) = app
                    .as_mut()
                    .finish_daemon_action(result, Finish::NotifyOnError)
                else {
                    return (false, String::new());
                };
                let msg = match dto.outcome {
                    EjectOutcome::Ejected => {
                        i18n("Drive safely removed. You can unplug it now.").to_string()
                    }
                    EjectOutcome::UnmountedOtherVolumesMounted => i18n(
                        "Backup partition unmounted. Other partitions on the drive are still mounted.",
                    )
                    .to_string(),
                };
                app.as_mut().passive_notification(QString::from(&msg));
                (true, String::new())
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

/// The connection-test code under which the edit page shows a refused `UpdateDestination`, or
/// `None` when it was saved.
fn update_refusal(outcome: DestinationUpdateOutcome) -> Option<ConnectionTestCode> {
    match outcome {
        DestinationUpdateOutcome::Saved => None,
        DestinationUpdateOutcome::OtherRepository => Some(ConnectionTestCode::OtherRepository),
    }
}

fn connection_test_code_from_dbus<T, E>(result: &Result<Result<T, E>, String>) -> &'static str
where
    E: Clone + Into<KesticDbusError>,
{
    let Ok(Err(err)) = result else {
        return "";
    };
    let dbus_err: KesticDbusError = err.clone().into();
    match dbus_err {
        KesticDbusError::WrongPassword(_) => ConnectionTestCode::WrongPassword.as_str(),
        KesticDbusError::AuthFailed(_) => ConnectionTestCode::AuthFailed.as_str(),
        KesticDbusError::DestinationUnreachable(_) => {
            ConnectionTestCode::DestinationUnreachable.as_str()
        }
        KesticDbusError::SecretStoreLocked(_) => ConnectionTestCode::SecretStoreLocked.as_str(),
        KesticDbusError::ResticUnavailable(_) => ConnectionTestCode::ResticUnavailable.as_str(),
        KesticDbusError::HostKeyUnknown(_) => ConnectionTestCode::UnknownHostKey.as_str(),
        KesticDbusError::HostKeyChanged(_) => ConnectionTestCode::HostKeyChanged.as_str(),
        _ => "",
    }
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

    /// The configured destinations in their order, as one text that changes whenever one is
    /// added or removed.
    pub(super) fn destination_ids_key(&self) -> QString {
        QString::from(configured_destination_ids().join("\n"))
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

    /// The question in the confirmation of «Take Over» for `snapshot_count` snapshots.
    pub(super) fn adopt_confirm_text(&self, snapshot_count: i32) -> QString {
        QString::from(&confirm_text(u64::try_from(snapshot_count).unwrap_or(0)))
    }

    /// Where the adoption run `run_id` on destination `dest_id` stands, as an
    /// [`crate::adopt::AdoptProgress`] in JSON; an empty `run_id` finds
    /// the adoption that runs on the destination, if any.
    pub(super) fn adoption_progress_json(&self, dest_id: &QString, run_id: &QString) -> QString {
        let guard = shared_state().lock_unpoisoned();
        let runs = guard.state.as_ref().map_or(&[][..], |s| &s.recent_runs[..]);
        let progress = adoption_progress(runs, &dest_id.to_string(), &run_id.to_string());
        QString::from(&serde_json::to_string(&progress).unwrap_or_default())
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

#[cfg(test)]
mod tests;
