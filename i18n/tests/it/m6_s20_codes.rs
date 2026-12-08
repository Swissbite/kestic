// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S20: the new connection-test codes and the D-Bus error `NotWritable` have their own
//! English text and a German translation in `po/de/kestic.po`.

use kestic_i18n::codes::{ConnectionTestCode, ServiceErrorCode};
use kestic_i18n::messages::{Message, UiText, connection_test_text};
use kestic_test_support::po::catalog;
use kestic_test_support::workspace::workspace_root;
use std::collections::HashMap;

/// msgid -> German translation of the singular catalog entries.
fn german_catalog() -> HashMap<String, String> {
    catalog(&workspace_root())
        .into_iter()
        .filter(|e| !e.plural)
        .map(|e| (e.msgid().to_string(), e.german()[0].clone()))
        .collect()
}

/// The message of a failed connection test with `code`; a raw detail fails the test.
fn test_message(code: ConnectionTestCode, detail: &str) -> Message {
    match connection_test_text(false, Some(code), detail) {
        UiText::Message(message) => message,
        UiText::Raw(raw) => panic!("{code:?} shows the raw detail {raw:?}"),
    }
}

/// The German translation of `message`, which must be there and differ from the English text.
fn german(catalog: &HashMap<String, String>, message: &Message) -> String {
    let text = catalog
        .get(message.msgid)
        .unwrap_or_else(|| panic!("no German translation of {:?}", message.msgid));
    assert!(!text.is_empty(), "empty German text of {:?}", message.msgid);
    assert_ne!(text, message.msgid, "untranslated: {:?}", message.msgid);
    text.clone()
}

/// AC-M6-20-2 (b): `unusable_ssh_name`, `unquotable_path` and `ssh_config_timeout` each have an
/// English and a German text of their own, which name the name or path where there is one.
#[test]
fn ac_m6_20_2_texts_de_en() {
    let catalog = german_catalog();

    let name = test_message(ConnectionTestCode::UnusableSshName, "nas*.lan");
    assert_eq!(
        name.english(),
        "The ssh configuration gives this server the name ‘nas*.lan’, which Kestic cannot enter in known_hosts. Check HostName and HostKeyAlias in the ssh configuration.",
        "(b) English, unusable name"
    );
    assert_eq!(
        german(&catalog, &name),
        "Die ssh-Konfiguration gibt diesem Server den Namen «%1», den Kestic nicht in known_hosts eintragen kann. Prüfen Sie HostName und HostKeyAlias in der ssh-Konfiguration.",
        "(b) German, unusable name"
    );

    let path = test_message(ConnectionTestCode::UnquotablePath, "/home/o'brien");
    assert_eq!(
        path.english(),
        "Kestic cannot pass the path ‘/home/o'brien’ to ssh: it contains a quote, backslash, percent sign, dollar sign or control character. SFTP destinations do not work while HOME or XDG_DATA_HOME points to such a folder.",
        "(b) English, unquotable path"
    );
    assert_eq!(
        german(&catalog, &path),
        "Kestic kann den Pfad «%1» nicht an ssh übergeben: Er enthält ein Anführungszeichen, einen Backslash, ein Prozent- oder Dollarzeichen oder ein Steuerzeichen. SFTP-Ziele funktionieren nicht, solange HOME oder XDG_DATA_HOME auf einen solchen Ordner zeigt.",
        "(b) German, unquotable path"
    );

    let timeout = test_message(ConnectionTestCode::SshConfigTimeout, "raw");
    assert_eq!(
        timeout.english(),
        "ssh did not finish reading its configuration in time. Check the commands the ssh configuration runs (Match exec) and test again.",
        "(b) English, ssh -G timeout"
    );
    assert_eq!(
        german(&catalog, &timeout),
        "ssh hat seine Konfiguration nicht rechtzeitig gelesen. Prüfen Sie die Befehle, die die ssh-Konfiguration ausführt (Match exec), und testen Sie erneut.",
        "(b) German, ssh -G timeout"
    );
}

/// AC-M6-20-3 (a), (b): `sftp_unavailable` has a translated text of its own, which is not the
/// text of an unreachable destination and does not show restic's raw text.
#[test]
fn ac_m6_20_3_sftp_unavailable_text() {
    let catalog = german_catalog();
    let raw = "subprocess ssh: subsystem request failed on channel 0";
    let message = test_message(ConnectionTestCode::SftpUnavailable, raw);
    assert_eq!(
        message.english(),
        "The server accepts the login but does not offer SFTP. Turn on SFTP on the server (in sshd_config: Subsystem sftp) and test again.",
        "(a) English"
    );
    assert_eq!(
        german(&catalog, &message),
        "Der Server nimmt die Anmeldung an, bietet aber kein SFTP an. Schalten Sie SFTP auf dem Server ein (in sshd_config: Subsystem sftp) und testen Sie erneut.",
        "(a) German"
    );
    assert_ne!(
        Some(message.msgid),
        match connection_test_text(false, Some(ConnectionTestCode::DestinationUnreachable), raw) {
            UiText::Message(unreachable) => Some(unreachable.msgid),
            UiText::Raw(_) => None,
        },
        "(b) not the text of an unreachable destination"
    );
    assert!(
        !message.english().contains(raw),
        "(b) restic's raw text is not shown"
    );
}

/// AC-M6-20-1 (b): the D-Bus error `NotWritable` has a German text, not the one of `Internal`.
#[test]
fn ac_m6_20_1_not_writable_text_de_en() {
    let catalog = german_catalog();
    let message = ServiceErrorCode::NotWritable.message();
    assert_eq!(
        message.english(),
        "The folder is not writable.",
        "(b) English"
    );
    assert_eq!(
        german(&catalog, &message),
        "Der Ordner ist nicht beschreibbar.",
        "(b) German"
    );
    assert_ne!(
        message.msgid,
        ServiceErrorCode::Internal.message().msgid,
        "(b) not the text of Internal"
    );
    // The GUI shows its own text for a refused delete of the restic it manages
    // (`remove_failure_text` in `gui/src/settings/restic_section_view.rs`).
    let gui = "Kestic cannot delete the restic it manages: its folder is not writable.";
    assert_eq!(
        catalog.get(gui).map(String::as_str),
        Some(
            "Kestic kann das von ihm verwaltete restic nicht löschen: Der Ordner ist nicht beschreibbar."
        ),
        "(b) German text in the GUI"
    );
}
