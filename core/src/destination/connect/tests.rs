// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::keys::list::KeyOwner;
use crate::model::{
    BackupId, DestinationKind, MaintenanceEntrySchedule, RetentionPolicy, Schedule, Source,
};
use std::path::PathBuf;

fn key(id: &str, current: bool) -> KeyEntry {
    KeyEntry {
        id: KeyId::parse(id).expect("key id"),
        owner: KeyOwner::new("u", "h").expect("owner"),
        created: "2026-12-01 10:00:00".to_string(),
        current,
    }
}

fn dest() -> Destination {
    Destination::new(
        "Repo",
        DestinationKind::Local {
            path: PathBuf::from("/tmp/repo"),
        },
    )
    .expect("dest")
}

fn runtime_input(chars: impl IntoIterator<Item = char>) -> String {
    chars.into_iter().collect()
}

/// AC-M7-511-3 (a): key role classification, fallback list normalization, and old daily candidate
/// eligibility.
#[test]
fn ac_511_3_key_role_classification_and_fallback() {
    let k_rec = key(&"1".repeat(64), true);
    let k_daily = key(&"2".repeat(64), false);
    let k_old = key(&"3".repeat(64), false);
    let k_other = key(&"4".repeat(64), false);

    let ctx = KeyRoleContext {
        daily_id: Some(k_daily.id.as_str()),
        recovery_id: Some(k_rec.id.as_str()),
        old_daily_id: Some(k_old.id.as_str()),
        used_recovery: true,
    };
    let entries = [
        k_rec.clone(),
        k_daily.clone(),
        k_old.clone(),
        k_other.clone(),
    ];
    let roles = classify_key_list(&entries, ctx);
    assert_eq!(roles[0].1, KeyRole::Recovery);
    assert_eq!(roles[1].1, KeyRole::Daily);
    assert_eq!(roles[2].1, KeyRole::Daily);
    assert_eq!(roles[3].1, KeyRole::Unknown);

    let daily_ctx = KeyRoleContext {
        used_recovery: false,
        ..Default::default()
    };
    assert_eq!(classify_key_role(&k_rec, daily_ctx), KeyRole::Daily);
    assert_eq!(classify_key_role(&k_other, daily_ctx), KeyRole::Unknown);

    let json = format!(
        r#"[{{"current":true,"id":"{}","userName":"u","hostName":"h","created":"2026-12-01 10:00:00"}},
            {{"current":false,"id":"{}","userName":"u","hostName":"h","created":"2026-12-01 10:00:00"}}]"#,
        "1".repeat(64),
        "3".repeat(64),
    );
    let initial = KeyList::parse(&json).expect("key list");
    let fallback = recovery_fallback_entries(&initial, &k_daily);
    assert_eq!(fallback.len(), 3);
    assert!(fallback[0].current);
    assert_eq!(fallback[0].id, k_daily.id);
    assert!(!fallback[1].current);
    assert!(!fallback[2].current);

    assert!(
        eligible_old_daily_candidate(
            Some(k_daily.clone()),
            k_daily.id.as_str(),
            k_rec.id.as_str()
        )
        .is_none()
    );
    assert!(
        eligible_old_daily_candidate(Some(k_rec.clone()), k_daily.id.as_str(), k_rec.id.as_str())
            .is_none()
    );
    assert!(
        eligible_old_daily_candidate(Some(k_old), k_daily.id.as_str(), k_rec.id.as_str()).is_some()
    );
}

/// AC-M7-511-3 (a): connect strategy, destination invariants, password validation, meta recovery
/// key detection, and shared-repository manual maintenance.
#[test]
fn ac_511_3_connect_invariants_strategy_and_shared_maintenance() {
    assert_eq!(
        decide_connect_strategy(false, false),
        ConnectStrategy::CheckReadOnlyThenDaily
    );
    assert_eq!(
        decide_connect_strategy(true, false),
        ConnectStrategy::AddDailyKey
    );
    assert_eq!(
        decide_connect_strategy(false, true),
        ConnectStrategy::AddDailyKey
    );

    let empty = String::new();
    let with_nul = runtime_input(['a', '\0', 'b']);
    let valid = runtime_input(std::iter::repeat_n('v', 5));
    assert_eq!(
        validate_connect_password(&empty),
        Err(ConnectPasswordError::Empty)
    );
    assert_eq!(
        validate_connect_password(&with_nul),
        Err(ConnectPasswordError::ContainsNul)
    );
    assert!(validate_connect_password(&valid).is_ok());

    let mut d = dest();
    d.read_only = true;
    d.password_via_env = true;
    d.set_active_recovery_kit(
        ActiveRecoveryKit {
            key_id: KeyId::parse("a".repeat(64)).expect("key id"),
            created: None,
            owner: None,
        },
        None,
    );
    normalize_new_destination_fields(&mut d);
    assert!(!d.read_only);
    assert!(!d.password_via_env);
    assert_eq!(d.recovery_kit, None);

    d.set_active_recovery_kit(
        ActiveRecoveryKit {
            key_id: KeyId::parse("b".repeat(64)).expect("key id"),
            created: None,
            owner: None,
        },
        None,
    );
    apply_read_only_connect_invariants(&mut d, true);
    assert!(d.read_only);
    assert!(d.password_via_env);
    assert_eq!(d.recovery_kit, None);
    assert_eq!(d.maintenance.prune, MaintenanceEntrySchedule::ManualOnly);
    assert_eq!(d.maintenance.check, MaintenanceEntrySchedule::ManualOnly);

    let entered = key(&"9".repeat(64), true);
    apply_key_add_connect_invariants(&mut d, true, Some(&entered));
    assert_eq!(d.recovery_kit_key(), Some(entered.id.as_str()));
    assert_eq!(
        d.active_recovery_kit()
            .and_then(|a| a.owner.as_ref().map(ToString::to_string))
            .as_deref(),
        Some("u@h")
    );
    apply_key_add_connect_invariants(&mut d, false, Some(&entered));
    assert_eq!(d.recovery_kit, None);

    let doc: MetaDocument = serde_json::from_value(serde_json::json!({
        "format": 1,
        "backup": {
            "id": BackupId::generate().expect("bid"),
            "name": "Docs",
            "source": Source::folder(PathBuf::from("/tmp/src")),
            "excludes": {},
            "schedule": Schedule::ManualOnly,
            "retention": RetentionPolicy::default(),
        },
        "keys": {
            "daily_key_id": null,
            "recovery_key_id": entered.id.clone(),
        }
    }))
    .expect("meta doc");
    assert!(is_recovery_key_in_meta(&[doc], entered.id.as_str()));

    let own_snap: ResticSnapshot = serde_json::from_value(serde_json::json!({
        "id": "00000001",
        "time": "2026-12-01T10:00:00Z",
        "hostname": "this-host",
        "paths": ["/tmp/src"],
        "tags": []
    }))
    .expect("snap");
    let foreign_snap: ResticSnapshot = serde_json::from_value(serde_json::json!({
        "id": "00000002",
        "time": "2026-12-01T10:00:00Z",
        "hostname": "other-host",
        "paths": ["/tmp/src"],
        "tags": []
    }))
    .expect("snap");

    let mut d_own = dest();
    assert!(!manual_maintenance_when_shared(
        &mut d_own,
        Some(&[own_snap]),
        "this-host",
    ));
    assert_ne!(
        d_own.maintenance.prune,
        MaintenanceEntrySchedule::ManualOnly
    );

    let mut d_foreign = dest();
    assert!(manual_maintenance_when_shared(
        &mut d_foreign,
        Some(&[foreign_snap]),
        "this-host",
    ));
    assert_eq!(
        d_foreign.maintenance.prune,
        MaintenanceEntrySchedule::ManualOnly
    );

    let mut d_err = dest();
    assert!(manual_maintenance_when_shared(
        &mut d_err,
        None,
        "this-host"
    ));
    assert_eq!(
        d_err.maintenance.check,
        MaintenanceEntrySchedule::ManualOnly
    );
}

/// AC-M7-511-3 (a): `validate_new_destination_password`, `missing_login`, and
/// `validate_old_daily_key_offer`.
#[test]
fn ac_511_3_add_password_login_and_offer_validation() {
    use crate::destination::DestinationSetupMode;
    use crate::destination::credentials::BackendCredentials;
    use crate::keys::password::PasswordProblem;
    use crate::model::{DestinationId, DestinationKind};

    let empty = String::new();
    let with_nul = runtime_input(['a', '\0', 'b']);
    let leading_ws = runtime_input([' ', 'a', 'b', 'c']);
    let valid = runtime_input(std::iter::repeat_n('g', 8));
    assert_eq!(
        validate_new_destination_password(DestinationSetupMode::ConnectExisting, &empty),
        Err(NewDestinationPasswordError::Empty)
    );
    assert_eq!(
        validate_new_destination_password(DestinationSetupMode::InitNew, &empty),
        Err(NewDestinationPasswordError::Empty)
    );
    assert_eq!(
        validate_new_destination_password(DestinationSetupMode::ConnectExisting, &with_nul),
        Err(NewDestinationPasswordError::ContainsNul)
    );
    assert_eq!(
        validate_new_destination_password(DestinationSetupMode::InitNew, &leading_ws),
        Err(NewDestinationPasswordError::InvalidPassword(
            PasswordProblem::EdgeWhitespace
        ))
    );
    assert!(validate_new_destination_password(DestinationSetupMode::InitNew, &valid).is_ok());

    let s3 = DestinationKind::S3 {
        endpoint: "s3.example.com".to_string(),
        bucket: "bucket-1".to_string(),
        path: None,
        region: None,
    };
    let rest = DestinationKind::Rest {
        url: "https://rest.example.com".to_string(),
        username: Some("alice".to_string()),
    };
    assert_eq!(
        missing_login(&BackendCredentials::none(), &s3).as_deref(),
        Some("s3_access_key")
    );
    assert_eq!(missing_login(&BackendCredentials::none(), &rest), None);

    let mut d = dest();
    let other_id = DestinationId::generate().expect("other");
    let other_kind = s3;
    assert_eq!(
        validate_old_daily_key_offer(&d, None, "k1"),
        Err(OfferValidationError::NotFound)
    );
    assert!(validate_old_daily_key_offer(&d, Some((&d.id, &d.kind, "k1")), "k1").is_ok());
    assert_eq!(
        validate_old_daily_key_offer(&d, Some((&other_id, &d.kind, "k1")), "k1"),
        Err(OfferValidationError::MismatchedOffer)
    );
    assert_eq!(
        validate_old_daily_key_offer(&d, Some((&d.id, &d.kind, "k1")), "k2"),
        Err(OfferValidationError::MismatchedOffer)
    );
    assert_eq!(
        validate_old_daily_key_offer(&d, Some((&d.id, &other_kind, "k1")), "k1"),
        Err(OfferValidationError::DestinationChanged)
    );
    d.read_only = true;
    assert_eq!(
        validate_old_daily_key_offer(&d, None, "k1"),
        Err(OfferValidationError::ReadOnlyDestination)
    );
    assert_eq!(
        validate_old_daily_key_offer(&d, Some((&d.id, &d.kind, "k1")), "k1"),
        Err(OfferValidationError::ReadOnlyDestination)
    );
}

fn assert_typographic_quotes(label: &str, msg: &str) {
    let ascii = kestic_test_support::source_texts::ascii_quoted(msg);
    assert!(
        ascii.is_empty(),
        "{label}: expected no ASCII quotes, found {} span(s)",
        ascii.len()
    );
    assert!(
        msg.contains('‘') && msg.contains('’'),
        "{label}: expected typographic ‘…’ quotes"
    );
}

/// AC-M6-30-3 (a): destination validation errors in `core` (local, S3, SFTP, generic) surfaced
/// verbatim to the user use typographic ‘…’ quotes instead of ASCII `'...'`.
#[test]
fn ac_m6_30_3_core_destination_validation_errors_quote_typographically() {
    use crate::destination::generic::GenericInputError;
    use crate::destination::s3;
    use crate::destination::sftp::{self, KnownHostsPaths};
    use std::ffi::{OsStr, OsString};
    use std::os::unix::ffi::OsStringExt;

    let relative = Destination::new(
        "local",
        DestinationKind::Local {
            path: PathBuf::from("relative/path"),
        },
    )
    .expect_err("relative path must fail")
    .to_string();
    assert_typographic_quotes("local relative path", &relative);

    let non_utf8 = Destination::new(
        "local",
        DestinationKind::Local {
            path: PathBuf::from(OsString::from_vec(b"/tmp/bad\xff".to_vec())),
        },
    )
    .expect_err("non-UTF-8 path must fail")
    .to_string();
    assert_typographic_quotes("local non-UTF-8 path", &non_utf8);

    let s3_bucket = s3::validate("https://s3.example.com", "BAD_BUCKET", None)
        .expect_err("invalid S3 bucket must fail")
        .to_string();
    assert_typographic_quotes("s3 bucket", &s3_bucket);

    let s3_dotdot = s3::check_path("a/../b")
        .expect_err("dotdot S3 path must fail")
        .to_string();
    assert_typographic_quotes("s3 dotdot", &s3_dotdot);

    let s3_hash = s3::check_path("a#b")
        .expect_err("hash in S3 path must fail")
        .to_string();
    assert_typographic_quotes("s3 hash", &s3_hash);

    let s3_region = s3::validate_region(Some("us east"))
        .expect_err("space in S3 region must fail")
        .to_string();
    assert_typographic_quotes("s3 region", &s3_region);

    let sftp_host = sftp::validate("bad host!", 22, "alice", "/srv/backup")
        .expect_err("invalid SFTP host must fail")
        .to_string();
    assert_typographic_quotes("sftp host", &sftp_host);

    let sftp_user = sftp::validate("example.com", 22, "-alice", "/srv/backup")
        .expect_err("invalid SFTP user must fail")
        .to_string();
    assert_typographic_quotes("sftp user", &sftp_user);

    let sftp_tilde = sftp::check_path("~/backup")
        .expect_err("tilde SFTP path must fail")
        .to_string();
    assert_typographic_quotes("sftp tilde", &sftp_tilde);

    let sftp_unquotable = KnownHostsPaths::from_vars(Some(OsStr::new("/tmp/a\"b")), None)
        .expect_err("quote in HOME must fail")
        .to_string();
    assert_typographic_quotes("sftp unquotable", &sftp_unquotable);

    let generic_errors = [
        (
            "generic scheme",
            GenericInputError::UnsupportedScheme("ftp:x".into()),
        ),
        (
            "generic missing address",
            GenericInputError::MissingAddress("b2:".into()),
        ),
        (
            "generic option address",
            GenericInputError::OptionLikeAddress("b2:-opt".into()),
        ),
        (
            "generic reserved var",
            GenericInputError::ReservedVariable("PATH".into()),
        ),
        (
            "generic duplicate var",
            GenericInputError::DuplicateVariable("FOO".into()),
        ),
        (
            "generic secret value",
            GenericInputError::SecretValueStored("B2_KEY".into()),
        ),
        (
            "generic secret url",
            GenericInputError::SecretInUrl("pass".into()),
        ),
        (
            "generic nul value",
            GenericInputError::NulInValue("FOO".into()),
        ),
    ];
    for (label, err) in generic_errors {
        assert_typographic_quotes(label, &err.to_string());
    }
}
