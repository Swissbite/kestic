// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Handbook URL resolution and external browser opening for `KesticApp`.

use super::qobject::KesticApp;
use crate::qt_bridge::ffi::{has_open_popup_in_active_window, open_external_url, ui_languages};
use cxx_qt_lib::QString;
use kestic_core::docs::{
    DocTarget, OFFLINE_DOCS_DIR, help_target_for_connection_test, help_target_for_error_kind,
    resolve_doc_url_for_languages,
};
use kestic_i18n::codes::{ConnectionTestCode, ErrorKind};
use std::path::PathBuf;

fn offline_docs_root() -> PathBuf {
    #[cfg(feature = "test-harness")]
    if let Ok(dir) = std::env::var("KESTIC_SMOKE_OFFLINE_DOCS_DIR") {
        return PathBuf::from(dir);
    }
    PathBuf::from(OFFLINE_DOCS_DIR)
}

fn try_open_url(url: &str) -> bool {
    #[cfg(feature = "test-harness")]
    if let Ok(log_path) = std::env::var("KESTIC_SMOKE_URL_LOG") {
        if !log_path.is_empty() {
            let _ = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&log_path)
                .and_then(|mut f| std::io::Write::write_all(&mut f, format!("{url}\n").as_bytes()));
        }
        return std::env::var("KESTIC_SMOKE_URL_FAIL").as_deref() != Ok("1");
    }
    open_external_url(url)
}

fn open_doc_target(target: DocTarget) -> QString {
    let langs = ui_languages();
    let url = resolve_doc_url_for_languages(target, &offline_docs_root(), &langs);
    if try_open_url(&url) {
        QString::default()
    } else {
        QString::from(&url)
    }
}

fn target_for_error_kind_str(error_kind: &str) -> DocTarget {
    ErrorKind::parse(error_kind).map_or(
        DocTarget {
            page: "troubleshooting",
            anchor: None,
        },
        help_target_for_error_kind,
    )
}

fn target_for_connection_test_str(code: &str) -> Option<DocTarget> {
    ConnectionTestCode::parse(code).and_then(help_target_for_connection_test)
}

impl KesticApp {}

impl crate::gui_helpers::GuiHelpersRust {
    /// Opens the handbook index in the browser; returns the resolved URL if no browser is
    /// available so the UI can show it for copying.
    pub(crate) fn open_handbook(&self) -> QString {
        open_doc_target(DocTarget {
            page: "",
            anchor: None,
        })
    }

    /// Opens the troubleshooting anchor (or custom-certificate guide) for `error_kind`; returns
    /// the resolved URL if opening the browser failed.
    pub(crate) fn open_help_for_error_kind(&self, error_kind: &QString) -> QString {
        open_doc_target(target_for_error_kind_str(&error_kind.to_string()))
    }

    /// Opens the troubleshooting anchor (or custom-certificate guide) for a destination
    /// connection-test code; returns the resolved URL if opening the browser failed.
    pub(crate) fn open_help_for_connection_test(&self, code: &QString) -> QString {
        let target = target_for_connection_test_str(&code.to_string()).unwrap_or(DocTarget {
            page: "troubleshooting",
            anchor: None,
        });
        open_doc_target(target)
    }

    /// Whether `code` maps to a troubleshooting anchor or guide chapter.
    pub(crate) fn connection_test_has_help(&self, code: &QString) -> bool {
        target_for_connection_test_str(&code.to_string()).is_some()
    }

    /// Whether the active window currently shows an open modal popup or dialog.
    pub(crate) fn has_open_modal_popup(&self) -> bool {
        has_open_popup_in_active_window()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_error_and_connection_codes_fall_back_safely() {
        let fallback = DocTarget {
            page: "troubleshooting",
            anchor: None,
        };
        assert_eq!(target_for_error_kind_str(""), fallback);
        assert_eq!(target_for_error_kind_str("../bad"), fallback);
        assert_eq!(target_for_error_kind_str("not_a_real_kind"), fallback);
        assert_eq!(
            target_for_error_kind_str("wrong_password"),
            DocTarget {
                page: "troubleshooting",
                anchor: Some("wrong_password"),
            }
        );

        assert_eq!(target_for_connection_test_str(""), None);
        assert_eq!(target_for_connection_test_str("../bad"), None);
        assert_eq!(target_for_connection_test_str("invalid_input"), None);
        assert_eq!(
            target_for_connection_test_str("wrong_password"),
            Some(DocTarget {
                page: "troubleshooting",
                anchor: Some("wrong_password"),
            })
        );
    }
}
