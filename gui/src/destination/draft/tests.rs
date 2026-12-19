// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::{
    DestinationDraftStateRust, DestinationPrefill, EnvVarDraft, env_fields_of, has_any_input_rust,
    host_from_url, type_card_for_prefill,
};
use cxx_qt_lib::QString;

#[test]
fn issue_692_destination_draft_host_from_url_and_prefill_card_mapping() {
    assert_eq!(
        host_from_url("https://backup.example.org:8000/repo"),
        "backup.example.org"
    );
    assert_eq!(host_from_url("http://[::1]:8000/"), "::1");
    assert_eq!(host_from_url("/local/path"), "");

    assert_eq!(type_card_for_prefill("local", "/mnt/b"), "folder");
    assert_eq!(type_card_for_prefill("s3", ""), "cloud");
    assert_eq!(
        type_card_for_prefill("generic", "rclone:remote:path"),
        "rclone"
    );
    assert_eq!(type_card_for_prefill("generic", "b2:bucket:path"), "cloud");
    assert_eq!(type_card_for_prefill("sftp", ""), "sftp");
}

#[test]
fn issue_692_destination_draft_env_fields_strip_secret_values() {
    let env = vec![
        EnvVarDraft {
            name: " B2_ACCOUNT_ID ".to_string(),
            secret: false,
            value: "123".to_string(),
            secret_touched: false,
        },
        EnvVarDraft {
            name: "B2_ACCOUNT_KEY".to_string(),
            secret: true,
            value: "super-secret".to_string(),
            secret_touched: true,
        },
    ];
    let fields = env_fields_of(&env);
    assert_eq!(fields[0].name, "B2_ACCOUNT_ID");
    assert_eq!(fields[0].value, "123");
    assert_eq!(fields[1].name, "B2_ACCOUNT_KEY");
    assert_eq!(fields[1].value, "");
}

#[test]
fn issue_692_destination_draft_has_any_input_covers_all_fields() {
    let default = DestinationDraftStateRust::default();
    assert!(!has_any_input_rust(&default, 0));
    assert!(has_any_input_rust(&default, 1));

    let setters: [(&str, fn(&mut DestinationDraftStateRust)); 15] = [
        ("name", |d| d.name = QString::from("n")),
        ("location", |d| d.location = QString::from("/tmp")),
        ("username", |d| d.username = QString::from("alice")),
        ("rest_password", |d| d.rest_password = QString::from("p")),
        ("endpoint", |d| d.endpoint = QString::from("https://s3")),
        ("bucket", |d| d.bucket = QString::from("b")),
        ("s3_path", |d| d.s3_path = QString::from("sub")),
        ("region", |d| d.region = QString::from("eu-central-1")),
        ("access_key_id", |d| d.access_key_id = QString::from("AK")),
        ("secret_access_key", |d| {
            d.secret_access_key = QString::from("SK")
        }),
        ("host", |d| d.host = QString::from("nas")),
        ("port", |d| d.port = QString::from("2222")),
        ("sftp_path", |d| d.sftp_path = QString::from("/srv/b")),
        ("repo_password", |d| d.repo_password = QString::from("pw")),
        ("repo_password_confirm", |d| {
            d.repo_password_confirm = QString::from("pw")
        }),
    ];
    for (field, set) in setters {
        let mut d = DestinationDraftStateRust::default();
        set(&mut d);
        assert!(
            has_any_input_rust(&d, 0),
            "has_any_input_rust must be true when {field} is set"
        );
    }

    let prefill = DestinationPrefill::default();
    assert_eq!(prefill.port, "22");
    assert_eq!(prefill.setup_mode, "init");
}
