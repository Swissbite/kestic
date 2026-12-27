// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;

#[test]
fn bucket_names_follow_the_s3_rules() {
    for ok in ["backup", "my-bucket.2026", "abc", &"a".repeat(63)] {
        assert!(is_valid_bucket_name(ok), "{ok} rejected");
    }
    for bad in [
        "ab",
        &"a".repeat(64),
        "Backup",
        "-backup",
        "backup-",
        "my..bucket",
        "my_bucket",
        "192.168.1.10",
        "",
    ] {
        assert!(!is_valid_bucket_name(bad), "{bad} accepted");
    }
}

#[test]
fn repository_uri_joins_endpoint_bucket_and_path() {
    assert_eq!(
        repository_uri("https://s3.example.com:9000/", "backup", None),
        "s3:https://s3.example.com:9000/backup"
    );
    assert_eq!(
        repository_uri("http://127.0.0.1:9000", "backup", Some("/laptop/home/")),
        "s3:http://127.0.0.1:9000/backup/laptop/home"
    );
    assert_eq!(
        repository_uri("https://s3.example.com", "backup", Some("  ")),
        "s3:https://s3.example.com/backup"
    );
}

#[test]
fn endpoint_needs_scheme_and_host_without_path() {
    assert!(normalized_endpoint("s3.example.com").is_err());
    assert!(normalized_endpoint("ftp://s3.example.com").is_err());
    assert!(normalized_endpoint("https://s3.example.com/backup").is_err());
    let with_login = format!(
        "https://{}:{}@s3.example.com",
        kestic_test_support::password::s3_key(16),
        kestic_test_support::password::s3_key(32)
    );
    assert!(normalized_endpoint(&with_login).is_err());
    assert_eq!(
        normalized_endpoint("HTTPS://S3.Example.com:9000/").expect("valid"),
        "https://s3.example.com:9000"
    );
}

#[test]
fn path_rejects_parent_segments() {
    assert!(validate("https://s3.example.com", "backup", Some("a/../b")).is_err());
    assert!(validate("https://s3.example.com", "backup", Some("a/b")).is_ok());
}

#[test]
fn region_rejects_spaces_and_control_characters() {
    for bad in ["eu west 1", "x\u{0}';id;'", "eu\tcentral"] {
        assert!(validate_region(Some(bad)).is_err(), "{bad:?} accepted");
    }
    assert!(validate_region(Some(" eu-central-1 ")).is_ok());
    assert!(validate_region(None).is_ok());
}

#[test]
fn path_rejects_characters_that_change_the_url() {
    for bad in [
        "laptop#one",
        "a?b",
        "a%41",
        "a/%2e%2e/b",
        "100%",
        "a\nb",
        "a//b",
        "a/./b",
        ".",
        "my forbidden zone",
        "my\"p",
        "tab\there",
    ] {
        assert!(
            validate("https://s3.example.com", "backup", Some(bad)).is_err(),
            "{bad} accepted"
        );
    }
}
