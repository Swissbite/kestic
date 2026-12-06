// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S11 (`AC-M6-11-3` (a)): one text for a locked password store, wherever a run, a connection
//! test, a kit step or the status bar meets it.

use kestic_i18n::codes::{BlockingKind, ConnectionTestCode, ErrorKind, ServiceErrorCode};
use kestic_i18n::messages::{Message, UiText};
use kestic_test_support::po::{catalog, translations};
use kestic_test_support::workspace::workspace_root;

const EN: &str = "The password store (KWallet) is locked. Kestic cannot access the destinations.";
const DE: &str =
    "Der Passwortspeicher (KWallet) ist gesperrt. Kestic kann nicht auf die Ziele zugreifen.";

fn german(msg: &Message) -> String {
    translations(&catalog(&workspace_root()))
        .get(msg.msgid)
        .cloned()
        .unwrap_or_else(|| panic!("msgid missing in po/de/kestic.po: {:?}", msg.msgid))
}

/// AC-M6-11-3 (a): runs (`error_kind`), connection tests, failed D-Bus calls (kit steps, starts)
/// and the status bar show the spec text in English and German.
#[test]
fn ac_m6_11_3_a_locked_password_store_text_everywhere() {
    let run = ErrorKind::SecretStoreLocked.message(None, false);
    assert_eq!(run.english(), EN, "(a) run text, English");
    assert_eq!(german(&run), DE, "(a) run text, German");

    let UiText::Message(test) = ConnectionTestCode::SecretStoreLocked.text("raw detail") else {
        panic!("(a) connection test shows the raw detail instead of the text");
    };
    assert_eq!(test.english(), EN, "(a) connection test text, English");
    assert_eq!(german(&test), DE, "(a) connection test text, German");

    let call = ServiceErrorCode::SecretStoreLocked.message();
    assert_eq!(call.english(), EN, "(a) failed call (kit step), English");
    assert_eq!(german(&call), DE, "(a) failed call (kit step), German");

    let bar = BlockingKind::SecretStoreLocked.message(None);
    assert_eq!(bar.english(), EN, "(a) status bar, English");
    assert_eq!(german(&bar), DE, "(a) status bar, German");
}
