// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Unit tests of `destination_input` (kept in their own file, NFR-12 file size).

use super::*;

fn code_of(err: Option<DestinationInputError>) -> Option<(ConnectionTestCode, String)> {
    match err {
        Some(DestinationInputError::Coded(code, detail)) => Some((code, detail)),
        _ => None,
    }
}

/// The form checks the S3 and SFTP fields with `core`'s rules.
#[test]
fn field_checks_follow_core() {
    let good = r#"{"endpoint":"https://s3.example.com","bucket":"kestic-backups","s3Path":"laptop/home","region":"eu-west-1","host":"[::1]","port":"22","username":"anna","sftpPath":"backups"}"#;
    let checks = field_checks(good);
    for field in [
        "endpoint", "bucket", "s3Path", "region", "host", "port", "username", "sftpPath",
    ] {
        assert_eq!(checks[field], true, "{field} accepted");
    }
    let bad = r#"{"endpoint":"https://h/x?y","bucket":"192.168.1.1","s3Path":"a/../b","region":"eu west","host":"dead:beef","port":"+22","username":"-o","sftpPath":"~/backups"}"#;
    let checks = field_checks(bad);
    for field in [
        "endpoint", "bucket", "s3Path", "region", "host", "port", "username", "sftpPath",
    ] {
        assert_eq!(checks[field], false, "{field} refused");
    }
    assert_eq!(field_checks(r#"{"s3Path":""}"#)["s3Path"], true, "no path");
    assert_eq!(field_checks("not json")["port"], false, "unreadable");
}

/// AC-M6-19-2: (a) a whole `..` folder in the SFTP path gives the path field its message and
/// (b) marks the path as refused, which keeps «Test Connection», and so «Next» and «Save»,
/// locked; a name such as `a..b` stays allowed.
#[test]
fn ac_m6_19_2_parent_segment_locks_the_sftp_path() {
    let fields = |path: &str| serde_json::json!({ "sftpPath": path }).to_string();
    let refused = field_checks(&fields("/srv/x/../repo"));
    assert_eq!(
        refused["sftpPathError"],
        kestic_i18n::messages::SFTP_PATH_WITH_PARENT,
        "(a) message"
    );
    assert_eq!(refused["sftpPath"], false, "(b) path refused");
    for path in ["/srv/a..b/repo", "backups/..x"] {
        let allowed = field_checks(&fields(path));
        assert_eq!(allowed["sftpPathError"], "", "(a) no message: {path}");
        assert_eq!(allowed["sftpPath"], true, "(b) accepted: {path}");
    }
}

/// AC-M5-03-1 (c): the form check behind «Test Connection» (and so «Anlegen») refuses an
/// unknown scheme with `core`'s code and accepts the known ones.
#[test]
fn ac_m5_03_1_unknown_scheme_keeps_adding_locked() {
    assert_eq!(
        code_of(generic_url_error("ftp:host:/x")),
        Some((
            ConnectionTestCode::UnsupportedScheme,
            "ftp:host:/x".to_string()
        )),
        "(c) unknown scheme"
    );
    assert!(
        generic_url_error("gs:bucket:/laptop").is_none(),
        "(c) known scheme"
    );
}

/// AC-M5-03-8 (a): the form check behind «Test Connection» (and so «Anlegen») refuses an
/// `azure:` or `gs:` destination without a credential variable with the code that names the
/// variables, and accepts one entered as plain value, as typed secret or as saved secret.
#[test]
fn ac_m5_03_8_missing_credential_variable_keeps_adding_locked() {
    let azure = "azure:kestic-container:/laptop";
    let azure_needs = Some((
        ConnectionTestCode::CredentialsNotEntered,
        "AZURE_ACCOUNT_KEY, AZURE_ACCOUNT_SAS, AZURE_FORCE_CLI_CREDENTIAL=true".to_string(),
    ));
    for env in [
        r"[]",
        r#"[{"name":"AZURE_ACCOUNT_NAME","secret":false,"value":"kestic"}]"#,
        r#"[{"name":"AZURE_ACCOUNT_KEY","secret":true,"value":""}]"#,
        r#"[{"name":"AZURE_FORCE_CLI_CREDENTIAL","secret":true,"value":"false"}]"#,
    ] {
        assert_eq!(
            code_of(generic_credentials_error(azure, env)),
            azure_needs,
            "(a) refused: {env}"
        );
    }
    assert_eq!(
        code_of(generic_credentials_error("gs:bucket:/laptop", "[]")),
        Some((
            ConnectionTestCode::CredentialsNotEntered,
            "GOOGLE_ACCESS_TOKEN, GOOGLE_APPLICATION_CREDENTIALS".to_string()
        )),
        "(a) gs: names its variables"
    );
    for env in [
        r#"[{"name":"AZURE_FORCE_CLI_CREDENTIAL","secret":false,"value":"true"}]"#,
        r#"[{"name":"AZURE_FORCE_CLI_CREDENTIAL","secret":true,"value":"true"}]"#,
        r#"[{"name":"AZURE_ACCOUNT_SAS","secret":true,"value":"sv=2024"}]"#,
        r#"[{"name":"AZURE_ACCOUNT_KEY","secret":true,"value":"","saved":true}]"#,
    ] {
        assert!(
            generic_credentials_error(azure, env).is_none(),
            "(a) accepted: {env}"
        );
    }
    assert!(
        generic_credentials_error("b2:bucket:laptop", "[]").is_none(),
        "(a) other schemes need no such variable"
    );
}

/// AC-M5-03-7 (b): a reserved or invalid variable name keeps «Anlegen» locked, with the name
/// in the message.
#[test]
fn ac_m5_03_7_reserved_variable_keeps_adding_locked() {
    for name in ["LD_PRELOAD", "HOME", "lower_case"] {
        let env = format!(r#"[{{"name":"{name}","secret":false,"value":"x"}}]"#);
        assert_eq!(
            code_of(generic_env_error(&env)),
            Some((ConnectionTestCode::ReservedVariable, name.to_string())),
            "(b) {name}"
        );
    }
    let ok = r#"[{"name":"B2_ACCOUNT_KEY","secret":true,"value":""}]"#;
    assert!(
        generic_env_error(ok).is_none(),
        "(b) a valid secret variable"
    );
}

/// AC-M6-21-1 (b): SFTP `NotWritable` uses the SFTP message with the Synology hint, while
/// local `NotWritable` keeps the local message.
#[test]
fn ac_m6_21_1_sftp_not_writable_gui_text() {
    let sftp_res = failed_test(ConnectionTestCode::NotWritable, "permission denied".into());
    let sftp_msg = connection_test_message_text(&sftp_res, true);
    assert!(
        sftp_msg.contains("Synology") && sftp_msg.to_lowercase().contains("not writable"),
        "SFTP test message: {sftp_msg}"
    );
    let local_msg = connection_test_message_text(&sftp_res, false);
    assert!(
        !local_msg.contains("Synology"),
        "Local test message: {local_msg}"
    );

    let err = KesticDbusError::NotWritable("permission denied".into());
    let action_sftp = destination_action_error_text(&err, true);
    assert!(
        action_sftp.contains("Synology") && action_sftp.to_lowercase().contains("not writable"),
        "SFTP action message: {action_sftp}"
    );
    let action_local = destination_action_error_text(&err, false);
    assert!(
        !action_local.contains("Synology"),
        "Local action message: {action_local}"
    );
}

/// Issue #481 (#481-4): GUI `field_checks` accepts valid IDN SFTP hosts, ASCII aliases and
/// IPv6, and rejects malformed, invisible-format and option-like hosts.
#[test]
fn issue_481_field_checks_accepts_sftp_idn_host() {
    let host_ok = |host: &str| {
        let json = serde_json::json!({ "host": host }).to_string();
        field_checks(&json)["host"].as_bool().expect("host bool")
    };
    assert!(host_ok("synology.däster.ch"), "IDN host accepted");
    assert!(host_ok("my_nas"), "SSH alias accepted");
    assert!(host_ok("::1"), "IPv6 accepted");
    assert!(!host_ok("a..b"), "empty label rejected");
    assert!(
        !host_ok("synology\u{200B}.däster.ch"),
        "invisible char rejected"
    );
    assert!(!host_ok("-oProxyCommand=x"), "SSH option rejected");
}

#[test]
fn issue_692_destination_draft_host_from_url_and_prefill_card_mapping() {
    assert_eq!(
        host_from_url("https://backup.example.org:8000/repo"),
        "backup.example.org"
    );
    assert_eq!(host_from_url("http://[::1]:8000/"), "::1");
    assert_eq!(host_from_url("https://[foo/bar"), "foo");
    assert_eq!(host_from_url("https://[::1"), "");
    assert_eq!(host_from_url("https://[a:b/c]"), "a");
    assert_eq!(host_from_url("https://[::1/64]/repo"), "");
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
    use cxx_qt_lib::QString;

    let default = DestinationDraftStateRust::default();
    assert!(!has_any_input_rust(&default, 0));
    assert!(has_any_input_rust(&default, 1));

    type DraftSetter = (&'static str, fn(&mut DestinationDraftStateRust));
    let setters: [DraftSetter; 15] = [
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
            d.secret_access_key = QString::from("SK");
        }),
        ("host", |d| d.host = QString::from("nas")),
        ("port", |d| d.port = QString::from("2222")),
        ("sftp_path", |d| d.sftp_path = QString::from("/srv/b")),
        ("repo_password", |d| d.repo_password = QString::from("pw")),
        ("repo_password_confirm", |d| {
            d.repo_password_confirm = QString::from("pw");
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

    let null_prefill: DestinationPrefill =
        serde_json::from_str(r#"{"kind":null,"typeCard":null,"setupMode":null,"port":null}"#)
            .expect("null prefill");
    assert_eq!(null_prefill.kind, "local");
    assert_eq!(null_prefill.type_card, "folder");
    assert_eq!(null_prefill.setup_mode, "init");
    assert_eq!(null_prefill.port, "22");

    let env = parse_env(&QString::from(
        r#"[{"name":"AZURE_ACCOUNT_KEY","secret":true,"value":null}]"#,
    ));
    assert_eq!(env.len(), 1);
    assert!(env[0].value.is_empty());

    let mut s3 = DestinationDraftStateRust {
        kind: QString::from("s3"),
        endpoint: QString::from(" https://s3.example "),
        bucket: QString::from(" my-bucket "),
        access_key_id: QString::from(" AK "),
        secret_access_key: QString::from(" SK "),
        ..DestinationDraftStateRust::default()
    };
    assert_eq!(
        compute_backend_secrets_json(&s3),
        r#"{"s3_access_key_id":"AK","s3_secret_access_key":"SK"}"#
    );
    assert_eq!(compute_service_label_code(&s3), "rclone");
    s3.kind = QString::from("generic");
    s3.location = QString::from("azure:container:/path");
    assert_eq!(compute_cloud_service(&s3), "azure");
    assert_eq!(compute_service_label_code(&s3), "azure");
    assert_eq!(compute_backend_secrets_json(&s3), r#"{"env":{}}"#);
    s3.env_json = QString::from(r#"[{"name":" AZURE_KEY ","secret":true,"value":"sec"}]"#);
    assert_eq!(
        compute_backend_secrets_json(&s3),
        r#"{"env":{"AZURE_KEY":"sec"}}"#
    );
}
