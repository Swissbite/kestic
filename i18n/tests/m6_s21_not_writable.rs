// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S21 (`AC-M6-21-1` (b)): English and German texts for non-writable SFTP destination paths.

use kestic_i18n::codes::ServiceErrorCode;
use kestic_i18n::messages::sftp_not_writable_message;
use kestic_test_support::po::catalog;
use kestic_test_support::workspace::workspace_root;

/// AC-M6-21-1 (b): the SFTP not-writable text (DE and EN) mentions «nicht beschreibbar» /
/// «not writable» and hints that SFTP servers such as Synology show only shared folders
/// (`/<Freigabe>/…` instead of `/volume1/…`).
#[test]
fn ac_m6_21_1_b_sftp_not_writable_text_de_and_en() {
    let msg = sftp_not_writable_message();
    let en = msg.english();
    assert!(
        en.to_lowercase().contains("not writable"),
        "(b) EN missing 'not writable': {en}"
    );
    assert!(
        en.contains("Synology"),
        "(b) EN missing Synology hint: {en}"
    );
    assert!(
        en.contains("/<share>/") && en.contains("/volume1/"),
        "(b) EN missing path hint: {en}"
    );

    let entries = catalog(&workspace_root());
    let po_entry = entries
        .iter()
        .find(|e| e.msgid() == msg.msgid)
        .unwrap_or_else(|| panic!("(b) missing msgid in po/de/kestic.po: {:?}", msg.msgid));
    let de = &po_entry.german()[0];
    assert!(
        de.contains("nicht beschreibbar"),
        "(b) DE missing 'nicht beschreibbar': {de}"
    );
    assert!(
        de.contains("Synology") && de.contains("Freigaben"),
        "(b) DE missing Synology/Freigaben hint: {de}"
    );
    assert!(
        de.contains("/<Freigabe>/") && de.contains("/volume1/"),
        "(b) DE missing path hint: {de}"
    );

    let svc_msg = ServiceErrorCode::NotWritable.message();
    let svc_en = svc_msg.english();
    assert!(
        svc_en.to_lowercase().contains("not writable"),
        "(b) ServiceErrorCode EN missing 'not writable': {svc_en}"
    );
    let svc_po = entries
        .iter()
        .find(|e| e.msgid() == svc_msg.msgid)
        .unwrap_or_else(|| panic!("(b) missing ServiceErrorCode::NotWritable msgid"));
    assert!(
        svc_po.german()[0].contains("nicht beschreibbar"),
        "(b) ServiceErrorCode DE missing 'nicht beschreibbar': {}",
        svc_po.german()[0]
    );
}
