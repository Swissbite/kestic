// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Destination CRUD, connection testing, password updates, unlocking and
//! taking backups over from a destination for [`super::qobject::KesticApp`].

use super::daemon_call::Lane;
use super::revisions::{
    CONFLICT_ANSWER, cached_destination_revision, is_conflict_reply, record_own, sent_revision,
};
use super::{Finish, dbus_error_text, qobject};
use crate::backup::dto_builders::json_or;
use crate::daemon_events::request_refresh;
use crate::destination::destination_input::{
    self, DestinationInputError, build_destination, connection_test_input,
    connection_test_message_text, connection_test_outcome, destination_action_error_text,
    generic_credentials_error, generic_env_error, generic_url_error, rest_url_error,
    revision_of_fields,
};
use crate::i18n::{daemon_unavailable_text, i18n, i18np, tr, tr_text};
use crate::state_cache::{BlockedAction, shared_state};
use cxx_qt::CxxQtType;
use cxx_qt_lib::QString;
use kestic_core::destination::generic;
use kestic_core::destination::local::{
    NotALocalPath, folder_dialog_start, local_path_from_dialog_url,
};
use kestic_core::destination::types::cards_ready_first;
use kestic_core::model::{Destination, DestinationKind};
use kestic_core::mount::current_home_dir;
use kestic_core::secrets::SecretValue;
use kestic_core::sync::LockUnpoisoned;
use kestic_daemon::dbus_api::{
    BackendSecrets, ConnectionTestResultDto, KesticClient, KesticDbusError,
};
use kestic_i18n::codes::{
    ConnectionNoteCode, ConnectionTestCode, DestinationUpdateOutcome, EjectOutcome, KeyFlowCode,
    ServiceErrorCode,
};
use std::path::PathBuf;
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

    pub(super) fn destination_revision(&self, dest_id: &QString) -> QString {
        QString::from(&cached_destination_revision(&dest_id.to_string()))
    }

    pub(super) fn update_destination_password(
        self: Pin<&mut Self>,
        dest_id: &QString,
        new_pw: &QString,
    ) -> i32 {
        let (dest_id, new_pw) = (dest_id.to_string(), new_pw.to_string());
        self.request_daemon_with(
            Lane::slow(&format!("password:{dest_id}")),
            move |client| client.update_destination_password(&dest_id, &new_pw),
            Result::is_ok,
            |mut app, result| match result {
                Ok(Ok(())) => {
                    request_refresh();
                    app.as_mut().show_action_error("");
                    app.as_mut().passive_notification(QString::from(
                        &i18n("Saved password updated").to_string(),
                    ));
                    (true, String::new())
                }
                Ok(Err(err)) => {
                    let text = dbus_error_text(&KesticDbusError::from(err));
                    (false, text)
                }
                Err(_) => (false, daemon_unavailable_text()),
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
                    app.as_mut()
                        .set_change_password_error_kind(QString::from(""));
                    (true, "changed".to_owned())
                }
                Ok(Err(err)) => {
                    let dbus_err = KesticDbusError::from(err);
                    let text = dbus_error_text(&dbus_err);
                    app.as_mut().show_action_error("");
                    if let KesticDbusError::KeyFlowFailed(ref code) = dbus_err {
                        if KeyFlowCode::parse(code) == Some(KeyFlowCode::OldDailyKeyKept) {
                            app.as_mut().set_change_password_error_kind(QString::from(
                                "old_daily_key_kept",
                            ));
                            request_refresh();
                            return (true, "old_key_kept".to_owned());
                        }
                        if KeyFlowCode::parse(code) == Some(KeyFlowCode::StoredPasswordWrong) {
                            app.as_mut().set_change_password_error_kind(QString::from(
                                "stored_password_wrong",
                            ));
                            return (false, text);
                        }
                    }
                    app.as_mut()
                        .set_change_password_error_kind(QString::from(""));
                    (false, text)
                }
                Err(_) => {
                    let text = daemon_unavailable_text();
                    app.as_mut().show_action_error("");
                    app.as_mut()
                        .set_change_password_error_kind(QString::from(""));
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

impl crate::gui_helpers::GuiHelpersRust {
    /// Folder chosen in the folder dialog as `{"path": "…", "error": "…"}`: a `file://` URL
    /// becomes its local path; a network address (e.g. `smb://…`) is rejected with a hint.
    pub(crate) fn local_folder_from_url(&self, url: &QString) -> QString {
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
    pub(crate) fn folder_dialog_start(&self, current: &QString) -> QString {
        let home = current_home_dir().unwrap_or_else(|| PathBuf::from("/"));
        QString::from(&folder_dialog_start(&current.to_string(), &home))
    }

    /// Why the repository URL and the variables of the generic form are refused, in the GUI
    /// language, as `{"url": "<text or empty>", "env": "<text or empty>"}`; `env_json` holds the
    /// variables with the typed values of the secret ones, for the check of the credential
    /// variables an `azure:` or `gs:` destination needs.
    pub(crate) fn generic_fields_errors(&self, url: &QString, env_json: &QString) -> QString {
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
    pub(crate) fn rest_url_error(&self, url: &QString) -> QString {
        QString::from(&rest_url_error(&url.to_string()).map_or_else(String::new, |e| e.text()))
    }

    /// Which S3 and SFTP fields of `fields_json` `core` accepts (JSON object of booleans).
    pub(crate) fn destination_field_checks(&self, fields_json: &QString) -> QString {
        QString::from(&destination_input::field_checks(&fields_json.to_string()).to_string())
    }

    /// Whether «Geheim» starts switched on for a new variable named `name`.
    pub(crate) fn env_var_secret_by_default(&self, name: &QString) -> bool {
        generic::secret_by_default(&name.to_string())
    }
}

#[cfg(test)]
mod tests;
