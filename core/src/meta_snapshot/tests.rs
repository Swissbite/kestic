// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::model::{Backup, DestinationId};
use std::path::PathBuf;

const DAILY: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const RECOVERY: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const OTHER: &str = "3333333333333333333333333333333333333333333333333333333333333333";

fn key_id(raw: &str) -> KeyId {
    KeyId::parse(raw).expect("key id")
}

fn keys(current: &str, ids: &[&str]) -> KeyList {
    let entries: Vec<String> = ids
        .iter()
        .map(|id| {
            format!(
                r#"{{"current":{},"id":"{id}","userName":"u","hostName":"h","created":"2026-12-01 10:00:00"}}"#,
                *id == current
            )
        })
        .collect();
    KeyList::parse(&format!("[{}]", entries.join(","))).expect("key list")
}

fn backup() -> Backup {
    Backup::new(
        "Fotos",
        Source::folder(PathBuf::from("/home/u/Fotos")),
        DestinationId::generate().expect("dest id"),
    )
    .expect("backup")
}

#[test]
fn keys_name_daily_and_recovery_key() {
    let k = MetaKeys::from_key_list(&keys(DAILY, &[DAILY, RECOVERY]), Some(RECOVERY));
    assert_eq!(k.daily_key_id.as_ref().map(KeyId::as_str), Some(DAILY));
    assert_eq!(
        k.recovery_key_id.as_ref().map(KeyId::as_str),
        Some(RECOVERY)
    );
}

#[test]
fn keys_opened_with_recovery_passphrase_name_no_daily_key() {
    let k = MetaKeys::from_key_list(&keys(RECOVERY, &[DAILY, RECOVERY]), Some(RECOVERY));
    assert_eq!(k.daily_key_id, None);
    assert_eq!(
        k.recovery_key_id.as_ref().map(KeyId::as_str),
        Some(RECOVERY)
    );
}

#[test]
fn keys_skip_a_recorded_recovery_key_that_is_gone() {
    let k = MetaKeys::from_key_list(&keys(DAILY, &[DAILY]), Some(RECOVERY));
    assert_eq!(k.daily_key_id.as_ref().map(KeyId::as_str), Some(DAILY));
    assert_eq!(k.recovery_key_id, None);
}

#[test]
fn fingerprint_follows_document_fields_only() {
    let b = backup();
    let base = meta_fingerprint(&b, None);
    let mut renamed = b.clone();
    renamed.name = "Bilder".into();
    assert_ne!(meta_fingerprint(&renamed, None), base, "name");
    let mut conditions = b.clone();
    conditions.overdue_threshold = Some(9);
    conditions.run_conditions.require_ac_power = !conditions.run_conditions.require_ac_power;
    assert_eq!(meta_fingerprint(&conditions, None), base, "run conditions");
    assert_ne!(meta_fingerprint(&b, Some(RECOVERY)), base, "recovery key");
}

#[test]
fn parse_refuses_newer_format_and_other_backup() {
    let b = backup();
    let doc = MetaDocument::new(&b, MetaKeys::default());
    let bytes = doc.to_bytes();
    assert_eq!(parse_meta_document(&bytes, &b.id).expect("own"), doc);
    let other = backup();
    assert!(matches!(
        parse_meta_document(&bytes, &other.id),
        Err(MetaDocumentError::OtherBackup { .. })
    ));
    let mut newer: serde_json::Value = serde_json::from_slice(&bytes).expect("json");
    newer["format"] = serde_json::json!(2);
    let newer = serde_json::to_vec(&newer).expect("json");
    assert!(matches!(
        parse_meta_document(&newer, &b.id),
        Err(MetaDocumentError::NewerFormat(2))
    ));
}

#[test]
fn old_daily_key_is_a_listed_daily_key_that_is_not_current() {
    let b = backup();
    let doc = MetaDocument::new(
        &b,
        MetaKeys {
            daily_key_id: Some(key_id(DAILY)),
            recovery_key_id: Some(key_id(RECOVERY)),
        },
    );
    let listed = keys(RECOVERY, &[DAILY, RECOVERY, OTHER]);
    assert_eq!(
        old_daily_key(std::slice::from_ref(&doc), &listed).map(|e| e.id.as_str()),
        Some(DAILY)
    );
    let removed = keys(RECOVERY, &[RECOVERY, OTHER]);
    assert_eq!(old_daily_key(&[doc], &removed), None);
}

#[test]
fn old_daily_key_is_never_a_key_named_as_recovery_key() {
    let b = backup();
    let written_with_recovery_key = MetaDocument::new(
        &b,
        MetaKeys {
            daily_key_id: Some(key_id(RECOVERY)),
            recovery_key_id: None,
        },
    );
    let written_with_daily_key = MetaDocument::new(
        &b,
        MetaKeys {
            daily_key_id: Some(key_id(DAILY)),
            recovery_key_id: Some(key_id(RECOVERY)),
        },
    );
    let listed = keys(DAILY, &[DAILY, RECOVERY]);
    assert_eq!(
        old_daily_key(
            &[written_with_recovery_key, written_with_daily_key],
            &listed
        ),
        None
    );
}

/// #414: `old_daily_key` requires `keys.current()` to be named as `recovery_key_id` in the
/// document: connecting with an everyday key or with a key written without a recorded kit
/// never offers another key for removal.
#[test]
fn old_daily_key_requires_current_to_be_recovery_key() {
    let b = backup();
    let doc_with_kit = MetaDocument::new(
        &b,
        MetaKeys {
            daily_key_id: Some(key_id(OTHER)),
            recovery_key_id: Some(key_id(RECOVERY)),
        },
    );
    // Connecting with an everyday key (`DAILY` current) must never offer `OTHER`.
    let daily_current = keys(DAILY, &[DAILY, RECOVERY, OTHER]);
    assert_eq!(
        old_daily_key(std::slice::from_ref(&doc_with_kit), &daily_current),
        None
    );

    // An instance without a recorded kit wrote `RECOVERY` as `daily_key_id` and no
    // `recovery_key_id`: connecting with `OTHER` or `RECOVERY` must not treat `doc` as naming an
    // old daily key.
    let doc_without_kit = MetaDocument::new(
        &b,
        MetaKeys {
            daily_key_id: Some(key_id(OTHER)),
            recovery_key_id: None,
        },
    );
    let recovery_current = keys(RECOVERY, &[RECOVERY, OTHER]);
    assert_eq!(old_daily_key(&[doc_without_kit], &recovery_current), None);
}

/// Cross-backup spoofing (`doc1` names `RECOVERY`, `doc2` lacks `recovery_key_id` and names
/// `OTHER`) and conflicting `daily_key_id` values across backups must return `None`.
#[test]
fn old_daily_key_cross_backup_spoof_and_ambiguous_daily_keys() {
    let b = backup();
    let doc_recovery = MetaDocument::new(
        &b,
        MetaKeys {
            daily_key_id: Some(key_id(RECOVERY)),
            recovery_key_id: Some(key_id(RECOVERY)),
        },
    );
    let doc_untrusted = MetaDocument::new(
        &b,
        MetaKeys {
            daily_key_id: Some(key_id(OTHER)),
            recovery_key_id: None,
        },
    );
    let listed = keys(RECOVERY, &[DAILY, RECOVERY, OTHER]);
    assert_eq!(
        old_daily_key(&[doc_recovery, doc_untrusted], &listed),
        None,
        "doc without matching recovery_key_id cannot supply daily_key_id"
    );

    let doc_a = MetaDocument::new(
        &b,
        MetaKeys {
            daily_key_id: Some(key_id(DAILY)),
            recovery_key_id: Some(key_id(RECOVERY)),
        },
    );
    let doc_b = MetaDocument::new(
        &b,
        MetaKeys {
            daily_key_id: Some(key_id(OTHER)),
            recovery_key_id: Some(key_id(RECOVERY)),
        },
    );
    assert_eq!(
        old_daily_key(&[doc_a, doc_b], &listed),
        None,
        "ambiguous distinct daily keys across backups return None"
    );
}

#[test]
fn transparent_command_feeds_the_document_through_printf() {
    let b = backup();
    let dest = crate::model::Destination::new(
        "USB",
        crate::model::DestinationKind::Local {
            path: PathBuf::from("/media/usb/repo"),
        },
    )
    .expect("dest");
    let resolved = ResolvedRestic {
        binary: PathBuf::from("/usr/bin/restic"),
        version: semver::Version::new(0, 18, 0),
    };
    let spec = meta_backup_spec(&b.id, &dest, &resolved, Path::new("kestic"), b"{'x'}\n");
    let shown = spec.to_transparent_shell_command();
    assert!(shown.starts_with("printf '%s' "), "{shown}");
    assert!(shown.contains(" | RESTIC_PASSWORD_COMMAND="), "{shown}");
    assert!(
        shown.contains("--stdin-filename kestic-meta.json"),
        "{shown}"
    );
}

#[test]
fn try_to_bytes_and_try_meta_fingerprint_return_err_for_non_utf8_source() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let mut b = backup();
    assert_eq!(
        MetaDocument::new(&b, MetaKeys::default())
            .try_to_bytes()
            .expect("valid UTF-8 bytes"),
        MetaDocument::new(&b, MetaKeys::default()).to_bytes()
    );
    assert_eq!(
        try_meta_fingerprint(&b, Some(RECOVERY)).expect("valid UTF-8 fingerprint"),
        meta_fingerprint(&b, Some(RECOVERY))
    );

    b.source = Source::folder(PathBuf::from(OsStr::from_bytes(b"/tmp/bad\xffpath")));
    assert!(
        MetaDocument::new(&b, MetaKeys::default())
            .try_to_bytes()
            .is_err(),
        "non-UTF-8 source must return Err rather than panicking"
    );
    assert!(
        try_meta_fingerprint(&b, None).is_err(),
        "non-UTF-8 source fingerprint must return Err rather than panicking"
    );
}
