// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Diagnostic report export backend for [`super::qobject::KesticApp`].

use super::daemon_call::Lane;
use super::qobject;
use crate::i18n::{daemon_unavailable_text, dbus_error_text, i18n, tr, tr_text};
use cxx_qt_lib::QString;
use kestic_core::clock::SystemClock;
use kestic_core::destination::local::{NotALocalPath, folder_dialog_start};
use kestic_core::diagnostics::{
    DiagnosticFileError, redact_diagnostic_text, resolve_diagnostic_save_path, suggested_filename,
    write_diagnostic_file,
};
use kestic_core::mount::current_home_dir;
use kestic_i18n::codes::ConnectionTestCode;
use kestic_i18n::messages::{self, Message};
use std::path::PathBuf;
use std::pin::Pin;

/// Builds a `file://` URL inside the user's home folder for `filename`.
fn suggested_file_url(filename: &str) -> String {
    let home = current_home_dir().unwrap_or_else(|| PathBuf::from("/"));
    let base = folder_dialog_start("", &home);
    if base.ends_with('/') {
        format!("{base}{filename}")
    } else {
        format!("{base}/{filename}")
    }
}

/// Writes `report` to `url` (a `file://` URL from the save dialog) without overwriting existing
/// files and returns JSON `{"status": "saved" | "error", "message": "…", "path": "…"}`.
fn save_diagnostic_file_reply(url: &str, report: &str) -> serde_json::Value {
    let path = match resolve_diagnostic_save_path(url) {
        Ok(path) => path,
        Err(NotALocalPath(address)) => {
            let message = if address.is_empty() {
                i18n("Choose a file on this computer.").to_string()
            } else {
                let safe_address = redact_diagnostic_text(&address, &[]);
                tr_text(&ConnectionTestCode::NotALocalPath.text(&safe_address))
            };
            return serde_json::json!({
                "status": "error",
                "message": message,
                "path": "",
            });
        }
    };
    match write_diagnostic_file(&path, report) {
        Ok(()) => {
            let path_text = path.display().to_string();
            serde_json::json!({
                "status": "saved",
                "message": i18n("Diagnostic file saved to %1").subs(&[&path_text]),
                "path": path_text,
            })
        }
        Err(DiagnosticFileError::Exists) => serde_json::json!({
            "status": "error",
            "message": tr(&Message::new(messages::KIT_FILE_EXISTS)),
            "path": "",
        }),
        Err(DiagnosticFileError::Failed(reason)) => {
            let safe_reason = redact_diagnostic_text(&reason, &[]);
            serde_json::json!({
                "status": "error",
                "message": i18n("The diagnostic file could not be saved: %1").subs(&[&safe_reason]),
                "path": "",
            })
        }
    }
}

impl qobject::KesticApp {
    /// Default filename (`kestic-diagnostics-<YYYY-MM-DD>.txt`) using `SystemClock`.
    pub(super) fn suggested_diagnostic_filename(&self) -> QString {
        QString::from(&suggested_filename(&SystemClock))
    }

    /// Requests the redacted diagnostic report from the daemon off the Qt thread.
    pub(super) fn fetch_diagnostics(self: Pin<&mut Self>) -> i32 {
        let build = kestic_daemon::build_id();
        self.request_daemon_with(
            Lane::Alone,
            move |client| client.export_diagnostics(build.version, build.commit),
            |_| false,
            |mut app, result| match result {
                Ok(Ok(dto)) => {
                    let file_url = suggested_file_url(&dto.suggested_filename);
                    let payload = serde_json::json!({
                        "suggestedFilename": dto.suggested_filename,
                        "suggestedFileUrl": file_url,
                        "report": dto.report,
                    });
                    (true, payload.to_string())
                }
                Ok(Err(err)) => {
                    let msg = dbus_error_text(&err);
                    app.as_mut().show_action_error(&msg);
                    (false, msg)
                }
                Err(_) => {
                    let msg = daemon_unavailable_text();
                    app.as_mut().show_action_error(&msg);
                    (false, msg)
                }
            },
        )
    }

    /// Saves `report` to the local file selected by `url` without overwriting existing files.
    pub(super) fn save_diagnostic_file(&self, url: &QString, report: &QString) -> QString {
        let reply = save_diagnostic_file_reply(&url.to_string(), &report.to_string());
        QString::from(&reply.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kestic_test_support::password::{assert_no_secret, strong_password};
    use kestic_test_support::tools::short_tempdir;
    use std::os::unix::fs::PermissionsExt;

    /// AC-M7-425-4: `save_diagnostic_file_reply` writes with 0600, refuses overwriting an existing
    /// file, rejects empty and `file:/...` paths, and redacts embedded URL credentials in errors.
    #[test]
    fn ac_m7_425_4_save_diagnostic_file_reply_outcomes() {
        let dir = short_tempdir("gui-diag-save");
        let target = dir.path().join("kestic-diagnostics-2026-12-09.txt");
        let url = format!("file://{}", target.display());
        let report = "Kestic diagnostic report\n";

        let saved = save_diagnostic_file_reply(&url, report);
        assert_eq!(saved["status"], "saved");
        assert_eq!(saved["path"], target.display().to_string());
        assert_eq!(std::fs::read_to_string(&target).expect("read"), report);
        let mode = std::fs::metadata(&target)
            .expect("meta")
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);

        let exists = save_diagnostic_file_reply(&url, "overwrite attempt");
        assert_eq!(exists["status"], "error");
        assert!(
            !exists["message"].as_str().unwrap_or_default().is_empty(),
            "exists error should explain why saving was refused"
        );
        assert_eq!(std::fs::read_to_string(&target).expect("unchanged"), report);

        let empty = save_diagnostic_file_reply("", report);
        assert_eq!(empty["status"], "error");

        let single_slash = save_diagnostic_file_reply("file:/tmp/diag.txt", report);
        assert_eq!(single_slash["status"], "error");

        let secret = strong_password();
        let remote = format!("smb://alice:{secret}@nas.example/share/diag.txt");
        let remote_reply = save_diagnostic_file_reply(&remote, report);
        assert_eq!(remote_reply["status"], "error");
        let err_msg = remote_reply["message"].as_str().expect("error string");
        assert_no_secret(err_msg, &secret, "diagnostic save error message");
    }
}
