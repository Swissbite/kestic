// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use crate::keys::list::KeyId;
use crate::model::{ActiveRecoveryKit, DestinationKind, MaintenanceEntrySchedule};
use crate::secrets::{InMemorySecretStore, SecretKind, SecretValue};
use std::path::PathBuf;

fn rest_dest(name: &str, url: &str, username: Option<&str>) -> Destination {
    Destination::new(
        name,
        DestinationKind::Rest {
            url: url.to_string(),
            username: username.map(str::to_string),
        },
    )
    .expect("rest dest")
}

fn s3_dest(name: &str, endpoint: &str, bucket: &str) -> Destination {
    Destination::new(
        name,
        DestinationKind::S3 {
            endpoint: endpoint.to_string(),
            bucket: bucket.to_string(),
            path: None,
            region: None,
        },
    )
    .expect("s3 dest")
}

fn runtime_input(chars: impl IntoIterator<Item = char>) -> String {
    chars.into_iter().collect()
}

/// AC-M7-511-1 (a), (b): `resolve_edit_credentials` keeps stored secrets on the same server,
/// refuses missing credentials on server change, and only requires a REST password on server change
/// if one was previously stored.
#[test]
fn ac_511_1_resolve_edit_credentials_respects_server_boundary() {
    let store = InMemorySecretStore::new();
    let saved_s3 = s3_dest("S3", "https://s3.example.com", "bucket-1");
    store
        .set_secret(
            &saved_s3.id,
            &SecretKind::S3AccessKey,
            &SecretValue::from_str_secret("ak"),
        )
        .expect("set ak");
    store
        .set_secret(
            &saved_s3.id,
            &SecretKind::S3SecretKey,
            &SecretValue::from_str_secret("sk"),
        )
        .expect("set sk");

    let mut same_server_s3 = s3_dest("S3", "https://s3.example.com:443", "bucket-2");
    same_server_s3.id = saved_s3.id.clone();
    let resolved = resolve_edit_credentials(
        &saved_s3,
        &same_server_s3,
        &BackendCredentials::none(),
        &store,
    )
    .expect("same server uses stored");
    assert_eq!(resolved.first_missing(&same_server_s3.kind), None);

    let mut other_server_s3 = s3_dest("S3", "https://other.example.com", "bucket-2");
    other_server_s3.id = saved_s3.id.clone();
    let err = resolve_edit_credentials(
        &saved_s3,
        &other_server_s3,
        &BackendCredentials::none(),
        &store,
    )
    .expect_err("other server must not reuse stored S3 keys");
    assert!(matches!(err, DestinationEditError::CredentialsRequired(_)));

    let saved_rest = rest_dest("REST", "https://nas.local:8000/repo", Some("alice"));
    let mut moved_rest = rest_dest("REST", "https://nas2.local:8000/repo", Some("alice"));
    moved_rest.id = saved_rest.id.clone();
    assert!(
        resolve_edit_credentials(
            &saved_rest,
            &moved_rest,
            &BackendCredentials::none(),
            &store
        )
        .is_ok(),
        "REST without stored password does not require one on server change"
    );

    store
        .set_secret(
            &saved_rest.id,
            &SecretKind::Rest,
            &SecretValue::from_str_secret("pw"),
        )
        .expect("set rest pw");
    let err = resolve_edit_credentials(
        &saved_rest,
        &moved_rest,
        &BackendCredentials::none(),
        &store,
    )
    .expect_err("REST with stored password must ask again on server change");
    assert!(matches!(
        err,
        DestinationEditError::CredentialsRequired(ref var) if var == "RESTIC_REST_PASSWORD"
    ));
}

/// AC-M7-511-1 (a): `decide_unchanged_connection`, `other_repository_detail`, and
/// `should_remember_repository_id`.
#[test]
fn ac_511_1_repository_id_decisions_and_detail() {
    let id_a =
        RepositoryId::from_cat_config(&format!(r#"{{"id":"{}","version":1}}"#, "a".repeat(64)))
            .expect("id a");
    let id_a_v2 =
        RepositoryId::from_cat_config(&format!(r#"{{"id":"{}","version":2}}"#, "a".repeat(64)))
            .expect("id a v2");
    let id_b = RepositoryId::parse(&"b".repeat(64)).expect("id b");

    assert_eq!(
        decide_unchanged_connection(None, &id_a),
        RepositoryMatch::Same
    );
    assert_eq!(
        decide_unchanged_connection(Some(&id_a), &id_a),
        RepositoryMatch::Same
    );
    assert_eq!(
        decide_unchanged_connection(Some(&id_a), &id_b),
        RepositoryMatch::Other
    );

    assert_eq!(other_repository_detail(&id_b, None), "bbbbbbbb");
    assert_eq!(
        other_repository_detail(&id_b, Some(&id_a)),
        "bbbbbbbb aaaaaaaa"
    );

    assert!(should_remember_repository_id(None, &id_a));
    assert!(!should_remember_repository_id(Some(&id_a), &id_a));
    assert!(should_remember_repository_id(Some(&id_a), &id_a_v2));
    assert!(!should_remember_repository_id(Some(&id_a), &id_b));
}

/// AC-M7-511-1 (a), (b): `update_edits_connection`, `validate_update_password`,
/// `validate_password_change`, `apply_password_change`, and `apply_destination_edit`.
#[test]
fn ac_511_1_update_helpers_and_field_preservation() {
    let mut saved = Destination::new(
        "Local",
        DestinationKind::Local {
            path: PathBuf::from("/tmp/a"),
        },
    )
    .expect("dest");
    saved.read_only = true;
    saved.password_via_env = true;
    let kit_key_id = KeyId::parse("1".repeat(64)).expect("key id");
    saved.set_active_recovery_kit(
        ActiveRecoveryKit {
            key_id: kit_key_id.clone(),
            created: None,
            owner: None,
        },
        None,
    );
    saved.maintenance.prune = MaintenanceEntrySchedule::ManualOnly;

    let mut renamed = saved.clone();
    renamed.name = "Renamed".to_string();
    assert!(!update_edits_connection(
        &saved,
        &renamed,
        &BackendCredentials::none(),
        DestinationSetupMode::ConnectExisting,
    ));
    assert!(update_edits_connection(
        &saved,
        &renamed,
        &BackendCredentials::none(),
        DestinationSetupMode::InitNew,
    ));

    let edge_both = runtime_input([' ', 'a', 'b', 'c', ' ']);
    let with_nul = runtime_input(['a', '\0', 'b']);
    let leading_ws = runtime_input([' ', 'a', 'b', 'c']);
    let empty = String::new();
    let valid = runtime_input(std::iter::repeat_n('p', 8));

    assert!(validate_update_password(DestinationSetupMode::ConnectExisting, &edge_both).is_ok());
    assert_eq!(
        validate_update_password(DestinationSetupMode::ConnectExisting, &with_nul),
        Err(DestinationUpdatePasswordError::ContainsNul)
    );
    assert_eq!(
        validate_update_password(DestinationSetupMode::InitNew, &leading_ws),
        Err(DestinationUpdatePasswordError::InvalidPassword(
            PasswordProblem::EdgeWhitespace
        ))
    );

    // Password change (`UpdateDestinationPassword`) rejects empty input and NUL bytes.
    assert_eq!(
        validate_password_change(&empty),
        Err(ConnectPasswordError::Empty)
    );
    assert_eq!(
        validate_password_change(&with_nul),
        Err(ConnectPasswordError::ContainsNul)
    );
    assert!(validate_password_change(&valid).is_ok());

    let mut target = renamed.clone();
    apply_destination_edit(&saved, &mut target, false);
    assert!(target.read_only);
    assert!(target.password_via_env);
    assert_eq!(target.recovery_kit_key(), Some(kit_key_id.as_str()));
    assert_eq!(
        target.maintenance.prune,
        MaintenanceEntrySchedule::ManualOnly
    );

    assert!(!apply_password_change(&mut target, true));
    assert!(apply_password_change(&mut target, false));
    assert!(!target.password_via_env);

    let mut target_new = renamed;
    apply_destination_edit(&saved, &mut target_new, true);
    assert!(!target_new.read_only);
    assert!(!target_new.password_via_env);
    assert_eq!(target_new.recovery_kit, None);
    assert_eq!(
        target_new.maintenance.prune,
        MaintenanceEntrySchedule::ManualOnly
    );
}
