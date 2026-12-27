// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[test]
fn scheme_needs_an_address_after_it() {
    assert_eq!(scheme("b2:bucket:path"), Some("b2"));
    assert_eq!(
        validate_url("rclone:"),
        Err(GenericInputError::MissingAddress("rclone:".to_string()))
    );
    assert!(validate_url("rclone:remote:backup").is_ok());
    assert!(validate_url("rclone:--log-file=/tmp/x").is_err());
    assert!(validate_url("gs:bucket:/\u{0}").is_err());
}

#[test]
fn secret_value_is_not_stored_in_the_variable() {
    let var = EnvVar {
        name: "B2_ACCOUNT_KEY".to_string(),
        secret: true,
        value: Some("x".to_string()),
    };
    assert!(matches!(
        validate_env(&[var]),
        Err(GenericInputError::SecretValueStored(_))
    ));
}
