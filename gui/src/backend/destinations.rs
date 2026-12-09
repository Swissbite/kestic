// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Destination CRUD, connection testing, password updates, unlocking, snapshot loading and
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
use crate::state_cache::{BlockedAction, save_kit_hint_snoozes_now, shared_state};
use crate::time_texts::{GuiTimeFormat, cached_daemon_now, daemon_now};
use cxx_qt_lib::QString;
use kestic_core::destination::generic;
use kestic_core::destination::local::{
    NotALocalPath, folder_dialog_start, local_path_from_dialog_url,
};
use kestic_core::destination::types::cards_ready_first;
use kestic_core::keys::recovery_kit::{
    KitFileWrite, KitHint, KitHintSnoozes, kit_created_date, kit_file_sources, kit_hint_snoozed,
    kit_lines, new_kit_passphrase, short_key_id, write_kit_file, write_kit_to_removable_drive,
};
use kestic_core::maintenance::current_local_hostname;
use kestic_core::model::{Destination, DestinationId, DestinationKind};
use kestic_core::mount::current_home_dir;
use kestic_core::secrets::SecretValue;
use kestic_core::sync::LockUnpoisoned;
use kestic_core::time_text::{DateLength, TimeFormat};
use kestic_daemon::dbus_api::{
    BackendSecrets, ConnectionTestResultDto, KesticDbusError, KitActivation,
};
use kestic_i18n::codes::{
    ConnectionNoteCode, ConnectionTestCode, DestinationUpdateOutcome, ErrorKind, ServiceErrorCode,
};
use kestic_i18n::messages::{self, Message};
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};

/// How many snapshot lists the window has asked for; a list answers the latest one only.
static SNAPSHOTS_ASKED: AtomicU64 = AtomicU64::new(0);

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
            |client| client.list_destination_types(),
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
            |client| client.list_removable_drives(),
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
        self.request_daemon(
            Lane::settings(),
            move |client| client.trust_host_key(&key),
            |app, result| {
                (
                    app.finish_daemon_action(result, Finish::Plain).is_some(),
                    String::new(),
                )
            },
        )
    }

    /// Replaces the changed SFTP host key in Kestic's known_hosts with the one the last
    /// connection test showed (`ReplaceHostKey`).
    pub(super) fn replace_host_key(self: Pin<&mut Self>, host_key_id: &QString) -> i32 {
        let key = host_key_id.to_string();
        self.request_daemon(
            Lane::settings(),
            move |client| client.replace_host_key(&key),
            |app, result| {
                (
                    app.finish_daemon_action(result, Finish::Plain).is_some(),
                    String::new(),
                )
            },
        )
    }

    pub(super) fn clear_connection_test_error(mut self: Pin<&mut Self>) {
        self.as_mut()
            .set_connection_test_error_kind(QString::default());
    }

    pub(super) fn add_destination(
        mut self: Pin<&mut Self>,
        fields_json: &QString,
        mode: &QString,
        repo_pw: &QString,
        backend_secrets_json: &QString,
    ) -> i32 {
        let Some(dest) = self
            .as_mut()
            .ok_or_show(build_destination(None, &fields_json.to_string()))
        else {
            self.as_mut().clear_connection_test_error();
            return 0;
        };
        let Some(backend) = self
            .as_mut()
            .ok_or_show(BackendSecrets::parse(&backend_secrets_json.to_string()))
        else {
            self.as_mut().clear_connection_test_error();
            return 0;
        };
        let (mode, repo_pw) = (mode.to_string(), repo_pw.to_string());
        let is_sftp = matches!(dest.kind, DestinationKind::Sftp { .. });
        // The state is fetched before the answer: it holds the new destination (a backup added
        // next needs its kind) or shows a locked password store.
        self.request_daemon(
            Lane::slow("add-destination"),
            move |client| client.add_destination(&dest, &mode, &repo_pw, &backend),
            move |mut app, result| {
                let err_code = connection_test_code_from_dbus(&result);
                let sftp_err = sftp_not_writable_override(&result, is_sftp);
                let id = app.as_mut().finish_daemon_action(result, Finish::Plain);
                if id.is_none() {
                    app.as_mut()
                        .set_connection_test_error_kind(QString::from(err_code));
                }
                if let Some(msg) = sftp_err {
                    app.as_mut().show_action_error(&msg);
                }
                app.as_mut().apply_cached_state();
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
        let Some(dest) = self
            .as_mut()
            .ok_or_show(build_destination(None, &fields_json.to_string()))
        else {
            self.as_mut().clear_connection_test_error();
            return 0;
        };
        let Some(backend) = self
            .as_mut()
            .ok_or_show(BackendSecrets::parse(&backend_secrets_json.to_string()))
        else {
            self.as_mut().clear_connection_test_error();
            return 0;
        };
        let repo_pw = repo_pw.to_string();
        let is_sftp = matches!(dest.kind, DestinationKind::Sftp { .. });
        self.request_daemon(
            Lane::slow("connect-destination"),
            move |client| {
                client.connect_destination(&dest, &repo_pw, &backend, as_recovery_passphrase)
            },
            move |mut app, result| {
                let err_code = connection_test_code_from_dbus(&result);
                let sftp_err = sftp_not_writable_override(&result, is_sftp);
                let dto = app.as_mut().finish_daemon_action(result, Finish::Plain);
                if dto.is_none() {
                    app.as_mut()
                        .set_connection_test_error_kind(QString::from(err_code));
                }
                if let Some(msg) = sftp_err {
                    app.as_mut().show_action_error(&msg);
                }
                app.as_mut().apply_cached_state();
                match dto {
                    Some(res) => (true, json_or(&res, "{}")),
                    None => (false, String::new()),
                }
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
        self.request_daemon(
            Lane::slow(&format!("remove-old-daily-key:{dest_id}")),
            move |client| client.remove_old_daily_key(&dest_id, &key_id, &removal_token),
            |app, result| {
                let removed = app.finish_daemon_action(result, Finish::Plain).is_some();
                (removed, String::new())
            },
        )
    }

    pub(super) fn dismiss_old_daily_key_offer(
        self: Pin<&mut Self>,
        removal_token: &QString,
    ) -> i32 {
        let removal_token = removal_token.to_string();
        self.request_daemon(
            Lane::slow("dismiss-old-daily-key-offer"),
            move |client| client.dismiss_old_daily_key_offer(&removal_token),
            |app, result| {
                let dismissed = app.finish_daemon_action(result, Finish::Plain).is_some();
                (dismissed, String::new())
            },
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
        let Some(dest) = self.as_mut().ok_or_show(build_destination(
            Some(&id.to_string()),
            &fields_json.to_string(),
        )) else {
            self.as_mut().clear_connection_test_error();
            return 0;
        };
        let Some(backend) = self
            .as_mut()
            .ok_or_show(BackendSecrets::parse(&backend_secrets_json.to_string()))
        else {
            self.as_mut().clear_connection_test_error();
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
        let sources: Option<Vec<PathBuf>> = {
            let guard = shared_state().lock_unpoisoned();
            guard
                .state
                .as_ref()
                .map(|state| kit_file_sources(&state.config.backups, &chosen_source.to_string()))
        };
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
        let sources: Option<Vec<PathBuf>> = {
            let guard = shared_state().lock_unpoisoned();
            guard
                .state
                .as_ref()
                .map(|state| kit_file_sources(&state.config.backups, &chosen_source.to_string()))
        };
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
    /// `created` (the short locale date, empty when unknown), `pending_key_id` (the full ID of
    /// a key due for removal, empty when there is none) and `pending_short_key_id` (that ID
    /// shortened).
    pub(super) fn recovery_kit_status(&self, dest_id: &QString) -> QString {
        let status = with_cached_destination(&dest_id.to_string(), kit_status_json);
        QString::from(
            &status
                .unwrap_or_else(|| serde_json::json!({"has_kit": false}))
                .to_string(),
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

    pub(super) fn remove_destination(self: Pin<&mut Self>, dest_id: &QString) -> i32 {
        let dest_id = dest_id.to_string();
        self.request_daemon(
            Lane::slow(&format!("remove-destination:{dest_id}")),
            move |client| client.remove_destination(&dest_id),
            |app, result| {
                (
                    app.finish_daemon_action(result, Finish::NotifyOnError)
                        .is_some(),
                    String::new(),
                )
            },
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

    /// Loads the snapshot list of `backup_id`; `snapshotsUpdated` tells QML when it is there.
    pub(super) fn load_backup_snapshots(mut self: Pin<&mut Self>, backup_id: &QString) {
        self.as_mut().set_snapshots_loading(true);
        self.as_mut().set_snapshots_error(QString::from(""));
        self.as_mut().set_snapshots_error_kind(QString::default());
        let b_id = backup_id.to_string();
        let wanted = b_id.clone();
        let asked = SNAPSHOTS_ASKED.fetch_add(1, Ordering::SeqCst) + 1;
        self.call_daemon(
            // A stale reply is dropped (below), so the requests need no order of their own.
            Lane::Alone,
            move |client| client.list_backup_snapshots(&b_id),
            move |mut app, listed| {
                // Only the list asked for last is shown, whichever backup the earlier ones were for.
                if SNAPSHOTS_ASKED.load(Ordering::SeqCst) != asked {
                    return;
                }
                let (dto, error, error_kind) = match listed {
                    Ok(Ok(dto)) => {
                        let error = dto.current_error.clone().unwrap_or_default();
                        let kind = dto.current_error_kind.map_or("", |k| k.as_str());
                        (Some(dto), error, kind)
                    }
                    Ok(Err(err)) => (None, dbus_error_text(&err), ""),
                    Err(_) => (None, daemon_unavailable_text(), ""),
                };
                shared_state().lock_unpoisoned().snapshots = dto;
                app.as_mut().set_snapshots_loading(false);
                app.as_mut().set_snapshots_error(QString::from(&error));
                app.as_mut()
                    .set_snapshots_error_kind(QString::from(error_kind));
                app.as_mut().set_snapshots_backup_id(QString::from(&wanted));
                app.as_mut().snapshots_updated();
            },
        );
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

/// `f` applied to the cached destination `dest_id`, if the window knows it.
/// The kit status of `dest` for the kit page and the «Security» row.
fn kit_status_json(dest: &Destination) -> serde_json::Value {
    let created = dest
        .recovery_kit_created
        .as_deref()
        .and_then(kit_created_date)
        .map_or_default(|date| GuiTimeFormat.date(date, DateLength::Short));
    serde_json::json!({
        "has_kit": dest.has_recovery_kit(),
        "key_id": dest.recovery_kit_key().map_or_default(short_key_id),
        "full_key_id": dest.recovery_kit_key().unwrap_or_default(),
        "created": created,
        "pending_key_id": dest
            .recovery_kit_pending_removal
            .as_ref()
            .map_or_default(|p| p.key_id.clone()),
        "pending_short_key_id": dest
            .recovery_kit_pending_removal
            .as_ref()
            .map_or_default(|p| short_key_id(&p.key_id)),
    })
}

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
    match result {
        Ok(KitActivation::Active) => ("active", String::new(), false),
        Ok(KitActivation::ActiveOldKitKept(err)) => {
            let locked = matches!(err, KesticDbusError::SecretStoreLocked(_));
            ("active_old_kit_kept", kit_outcome_detail(&err), locked)
        }
        Ok(KitActivation::NotActive(err)) => {
            let locked = matches!(err, KesticDbusError::SecretStoreLocked(_));
            ("not_active", kit_outcome_detail(&err), locked)
        }
        Ok(KitActivation::PossiblyNotActive(err)) => {
            let locked = matches!(err, KesticDbusError::SecretStoreLocked(_));
            ("possibly_not_active", kit_outcome_detail(&err), locked)
        }
        Err(_) => ("possibly_not_active", daemon_unavailable_text(), false),
    }
}

/// Why a listing of the daemon failed: the message of `kind`, or the daemon's own detail when
/// the kind is unknown; empty without a failure.
fn listing_error_text(kind: Option<ErrorKind>, detail: Option<&str>) -> String {
    match kind {
        None => String::new(),
        Some(ErrorKind::Unknown) => detail.unwrap_or_default().to_string(),
        Some(kind) => tr(&kind.message(None, false)),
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
    let trimmed_mount = mount_point.trim();
    let display_name = if drive_name.trim().is_empty() {
        trimmed_mount
    } else {
        drive_name.trim()
    };
    match write_kit_to_removable_drive(Path::new(trimmed_mount), text, sources) {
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
mod tests {
    use super::*;

    /// AC-M5-05-7 (a), (b): an `UpdateDestination` that found another repository after a passed
    /// test is not «saved» but shown as another backup destination.
    #[test]
    fn ac_m5_05_7_refused_update_is_shown_as_other_repository() {
        assert_eq!(update_refusal(DestinationUpdateOutcome::Saved), None);
        assert_eq!(
            update_refusal(DestinationUpdateOutcome::OtherRepository),
            Some(ConnectionTestCode::OtherRepository)
        );
    }

    /// M6-S10: the kit page and the «Security» row count an empty recorded key ID as no kit,
    /// as the overview and the tray do.
    #[test]
    fn m6_s10_empty_kit_key_is_no_kit_on_the_kit_page() {
        let mut dest = Destination::new(
            "NAS",
            DestinationKind::Local {
                path: "/srv/repo".into(),
            },
        )
        .expect("destination");
        dest.recovery_kit_key_id = Some(String::new());
        assert_eq!(
            kit_status_json(&dest)["has_kit"],
            serde_json::json!(false),
            "an empty key ID is no kit"
        );
        dest.recovery_kit_key_id = Some("4f2a9c0b".to_owned());
        assert_eq!(
            kit_status_json(&dest)["has_kit"],
            serde_json::json!(true),
            "a recorded key ID is a kit"
        );
    }

    /// The kit page hands the full ID of the kit it shows to `ActivateRecoveryKit` as the kit it
    /// replaces, so the daemon can refuse a renewal of a kit the page never showed; without a kit
    /// it hands an empty ID.
    #[test]
    fn kit_page_knows_the_full_id_of_the_shown_kit() {
        let mut dest = Destination::new(
            "NAS",
            DestinationKind::Local {
                path: "/srv/repo".into(),
            },
        )
        .expect("destination");
        assert_eq!(
            kit_status_json(&dest)["full_key_id"],
            serde_json::json!(""),
            "no kit: empty ID"
        );
        let full = "4f2a9c0b".repeat(8);
        dest.recovery_kit_key_id = Some(full.clone());
        assert_eq!(
            kit_status_json(&dest)["full_key_id"],
            serde_json::json!(full),
            "the full recorded ID"
        );
    }

    /// AC-M6-03-5 (a), (b), (c): `save_kit_file_reply` returns structured JSON for `saved`,
    /// `saved_in_source` (incl. percent-encoded `%2e%2e` and `file://localhost`), and `error`
    /// (unknown sources, non-local URLs, empty URLs, and existing files).
    #[test]
    fn ac_m6_03_5_save_kit_file_reply_outcomes() {
        let dir = kestic_test_support::tools::short_tempdir("kestic-kit-save");
        let root = dir.path().canonicalize().expect("canonical");
        let home = root.join("home");
        let usb = root.join("usb");
        std::fs::create_dir_all(&home).expect("home");
        std::fs::create_dir_all(&usb).expect("usb");
        let sources = vec![home.clone()];

        // Unknown daemon state refuses safely as JSON error.
        let unknown =
            save_kit_file_reply(&format!("file://{}/kit.txt", usb.display()), "kit", None);
        assert_eq!(unknown["status"], "error", "unknown sources -> error");
        assert!(
            !unknown["message"].as_str().unwrap_or("").is_empty(),
            "unknown sources has message"
        );

        // Non-local URLs return localized error JSON (never raw `not a local path:`).
        for remote in [
            "smb://user:pw@nas/share/kit.txt",
            "file://nas/share/kit.txt",
        ] {
            let err = save_kit_file_reply(remote, "kit", Some(&sources));
            assert_eq!(err["status"], "error", "{remote} -> error");
            let msg = err["message"].as_str().unwrap_or("");
            assert!(!msg.is_empty(), "{remote} has message");
            assert!(
                !msg.starts_with("not a local path:"),
                "{remote} must be localized, got {msg:?}"
            );
            assert!(!msg.contains("pw"), "{remote} must not leak URL password");
        }

        // Empty URLs return error JSON.
        for empty in ["", "file://"] {
            let err = save_kit_file_reply(empty, "kit", Some(&sources));
            assert_eq!(err["status"], "error", "{empty:?} -> error");
            assert!(!err["message"].as_str().unwrap_or("").is_empty());
        }

        // Outside all sources -> `saved` with empty message.
        let out_path = usb.join("kit.txt");
        let saved = save_kit_file_reply(
            &format!("file://{}", out_path.display()),
            "kit outside",
            Some(&sources),
        );
        assert_eq!(saved["status"], "saved", "(b) outside -> saved");
        assert_eq!(saved["message"], "", "(b) outside has no warning");
        assert_eq!(
            std::fs::read_to_string(&out_path).expect("read"),
            "kit outside"
        );

        // Inside source via percent-encoded `%2e%2e` -> `saved_in_source` with warning.
        let encoded_url = format!("file://{}/%2e%2e/home/kit-enc.txt", usb.display());
        let warn = save_kit_file_reply(&encoded_url, "kit enc", Some(&sources));
        assert_eq!(
            warn["status"], "saved_in_source",
            "(a) %2e%2e traversal -> saved_in_source"
        );
        assert!(
            !warn["message"].as_str().unwrap_or("").is_empty(),
            "(a) warning message present"
        );
        assert_eq!(
            std::fs::read_to_string(home.join("kit-enc.txt")).expect("read"),
            "kit enc"
        );

        // `file://localhost/...` inside source -> `saved_in_source`.
        let localhost_url = format!("file://localhost{}/kit-local.txt", home.display());
        let warn2 = save_kit_file_reply(&localhost_url, "kit local", Some(&sources));
        assert_eq!(
            warn2["status"], "saved_in_source",
            "(a) file://localhost -> saved_in_source"
        );

        // Overwriting existing file inside source -> `error`.
        let exists = save_kit_file_reply(&localhost_url, "overwrite", Some(&sources));
        assert_eq!(exists["status"], "error", "existing file -> error");
        assert_eq!(
            std::fs::read_to_string(home.join("kit-local.txt")).expect("read"),
            "kit local"
        );
    }

    /// Issue #388 (#388-3): `save_kit_to_drive_reply` writes `kestic-recovery-kit.txt` to the
    /// removable drive mount point, verifies read-back, suggests unmounting on success, warns when
    /// inside a backup source, and rejects missing mount points or existing files.
    #[test]
    fn issue_388_save_kit_to_drive_reply_outcomes() {
        let dir = kestic_test_support::tools::short_tempdir("kestic-kit-drive");
        let root = dir.path().canonicalize().expect("canonical");
        let home = root.join("home");
        let usb = root.join("usb");
        std::fs::create_dir_all(&home).expect("home");
        std::fs::create_dir_all(&usb).expect("usb");
        let sources = vec![home.clone()];

        let missing = save_kit_to_drive_reply(
            &root.join("missing").to_string_lossy(),
            "USB-Disk",
            "kit",
            Some(&sources),
        );
        assert_eq!(missing["status"], "error", "missing mount point -> error");

        let saved = save_kit_to_drive_reply(
            &usb.to_string_lossy(),
            "USB-Disk",
            "kit usb",
            Some(&sources),
        );
        assert_eq!(saved["status"], "saved", "outside source -> saved");
        let msg = saved["message"].as_str().unwrap_or("");
        assert!(msg.contains("USB-Disk"), "message names the drive: {msg}");
        assert!(
            msg.to_lowercase().contains("unmount") || msg.to_lowercase().contains("eject"),
            "message suggests unmounting: {msg}"
        );
        assert_eq!(
            std::fs::read_to_string(usb.join("kestic-recovery-kit.txt")).expect("read"),
            "kit usb"
        );

        let exists = save_kit_to_drive_reply(
            &usb.to_string_lossy(),
            "USB-Disk",
            "overwrite",
            Some(&sources),
        );
        assert_eq!(exists["status"], "error", "existing file -> error");

        let in_source = save_kit_to_drive_reply(
            &home.to_string_lossy(),
            "Home-Disk",
            "kit home",
            Some(&sources),
        );
        assert_eq!(
            in_source["status"], "saved_in_source",
            "inside source -> saved_in_source"
        );
    }
}
