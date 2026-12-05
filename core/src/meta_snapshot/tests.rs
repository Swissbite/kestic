// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::model::{Backup, DestinationId};
use std::path::PathBuf;

const DAILY: &str = "1111111111111111111111111111111111111111111111111111111111111111";
const RECOVERY: &str = "2222222222222222222222222222222222222222222222222222222222222222";
const OTHER: &str = "3333333333333333333333333333333333333333333333333333333333333333";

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
    assert_eq!(k.daily_key_id.as_deref(), Some(DAILY));
    assert_eq!(k.recovery_key_id.as_deref(), Some(RECOVERY));
}

#[test]
fn keys_opened_with_recovery_passphrase_name_no_daily_key() {
    let k = MetaKeys::from_key_list(&keys(RECOVERY, &[DAILY, RECOVERY]), Some(RECOVERY));
    assert_eq!(k.daily_key_id, None);
    assert_eq!(k.recovery_key_id.as_deref(), Some(RECOVERY));
}

#[test]
fn keys_skip_a_recorded_recovery_key_that_is_gone() {
    let k = MetaKeys::from_key_list(&keys(DAILY, &[DAILY]), Some(RECOVERY));
    assert_eq!(k.daily_key_id.as_deref(), Some(DAILY));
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
            daily_key_id: Some(DAILY.into()),
            recovery_key_id: Some(RECOVERY.into()),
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
            daily_key_id: Some(RECOVERY.into()),
            recovery_key_id: None,
        },
    );
    let written_with_daily_key = MetaDocument::new(
        &b,
        MetaKeys {
            daily_key_id: Some(DAILY.into()),
            recovery_key_id: Some(RECOVERY.into()),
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
