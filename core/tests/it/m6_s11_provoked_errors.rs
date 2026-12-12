// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S11 (`AC-M6-11-2`, `AC-M6-11-4`, append-only): provoked restic and backend failures against
//! real `restic` and `rest-server` instances.

use crate::common;

use common::{ResticRig, VersionDependent, execute_backup, latest_restic, restic_binaries_all};
use kestic_core::backup::{BackupRunError, execute_retention};
use kestic_core::destination::credentials::BackendCredentials;
use kestic_core::destination::{DestinationError, probe_repository};
use kestic_core::model::{
    Backup, Destination, DestinationKind, KeepCount, RetentionPolicy, RunStatus, Source,
};
use kestic_core::restic::{RecoveryAction, ResticFailureKind, Transport, classify_exit_for};
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_i18n::codes::ErrorKind;
use kestic_test_support::password::strong_password;
use kestic_test_support::po::{catalog, translations};
use kestic_test_support::process::KillOnDrop;
use kestic_test_support::repo_template::copy_template_repo;
use kestic_test_support::tools::{
    RestServerGuard, free_loopback_port, rest_server_binary, wait_listening,
};
use kestic_test_support::workspace::workspace_root;
use std::fs;
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;
use tempfile::TempDir;
use time::macros::datetime;

fn german(msgid: &str) -> String {
    translations(&catalog(&workspace_root()))
        .get(msgid)
        .cloned()
        .unwrap_or_else(|| panic!("msgid missing in po/de/kestic.po: {msgid:?}"))
}

fn make_backup(name: &str, dest: &Destination, src: &Path) -> Backup {
    let mut b = Backup::new(name, Source::folder(src), dest.id.clone()).expect("valid backup");
    b.retention = RetentionPolicy {
        keep_last: Some(KeepCount::Count(1)),
        ..RetentionPolicy::empty()
    };
    b
}

/// AC-M6-11-4 (a), (b): `rest-server --tls` with a self-signed certificate fails both the
/// connection test and a backup run with `CertificateUntrusted`, the trusted-certificate message
/// (no raw x509 string, DE and EN) and no «Open Guide» action in MVP.
#[test]
fn ac_m6_11_4_untrusted_tls_certificate_in_connection_test_and_run() {
    let tmp = TempDir::new().expect("tempdir");
    let cert = tmp.path().join("cert.pem");
    let key = tmp.path().join("key.pem");
    let out = Command::new("openssl")
        .args([
            "req",
            "-x509",
            "-newkey",
            "rsa:2048",
            "-nodes",
            "-keyout",
            &key.to_string_lossy(),
            "-out",
            &cert.to_string_lossy(),
            "-days",
            "1",
            "-subj",
            "/CN=127.0.0.1",
            "-addext",
            "subjectAltName = IP:127.0.0.1",
        ])
        .output()
        .expect("run openssl");
    assert!(out.status.success(), "openssl failed: {:?}", out);

    let port = free_loopback_port();
    let data = tmp.path().join("rest-data");
    fs::create_dir_all(&data).expect("mkdir rest-data");
    let addr = format!("127.0.0.1:{port}");
    let mut cmd = Command::new(rest_server_binary());
    cmd.args([
        "--path",
        &data.to_string_lossy(),
        "--listen",
        &addr,
        "--no-auth",
        "--tls",
        "--tls-cert",
        &cert.to_string_lossy(),
        "--tls-key",
        &key.to_string_lossy(),
    ]);
    let mut server = KillOnDrop::spawn(
        cmd.stdout(Stdio::null()).stderr(Stdio::null()),
        "rest-server",
    );
    let _stream = wait_listening(
        Some(&mut server),
        port,
        Duration::from_secs(5),
        "rest-server",
        String::new,
    );

    let rig = ResticRig::new(
        tmp.path(),
        &latest_restic(),
        datetime!(2026-12-01 10:00:00 UTC),
    );
    let dest = Destination::new(
        "TLS",
        DestinationKind::Rest {
            url: format!("https://{addr}"),
            username: None,
        },
    )
    .expect("valid TLS rest dest");
    let pw = strong_password();
    rig.store
        .set_secret(
            &dest.id,
            &SecretKind::Repo,
            &SecretValue::from_str_secret(&pw),
        )
        .expect("store pw");
    let runtime = rig.runtime();

    let probe_err = probe_repository(&dest, &BackendCredentials::default(), &runtime)
        .expect_err("connection test must fail on untrusted cert");
    assert!(
        matches!(probe_err, DestinationError::UntrustedTls(_)),
        "(a) connection test mapped to CertificateUntrusted, got: {probe_err:?}"
    );

    let src = tmp.path().join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("a.txt"), "hello").unwrap();
    let state_dir = tmp.path().join("state");
    let backup = make_backup("TLS-Backup", &dest, &src);
    let run_err = execute_backup(&backup, &dest, &state_dir, &runtime, None, &[], |_| {})
        .expect_err("backup run must fail on untrusted cert");
    match run_err {
        BackupRunError::Destination(DestinationError::UntrustedTls(_)) => {}
        other => panic!("expected Destination(CertificateUntrusted), got {other:?}"),
    }

    let msg = ErrorKind::CertificateUntrusted.message(None, false);
    assert_eq!(
        msg.english(),
        "The server’s certificate is not trusted. Install the server’s certificate authority in the system.",
        "(a)/(b) EN message"
    );
    assert_eq!(
        german(msg.msgid),
        "Dem Zertifikat des Servers wird nicht vertraut. Installieren Sie die Zertifizierungsstelle des Servers im System.",
        "(a)/(b) DE message"
    );

    let x509_pres = classify_exit_for(
        Transport::Other,
        1,
        Some("Fatal: unable to open repository: x509: certificate signed by unknown authority"),
        Vec::new(),
        "",
    );
    assert_eq!(
        x509_pres.kind,
        ResticFailureKind::CertificateUntrusted,
        "(a) restic x509 stderr classified as CertificateUntrusted"
    );
    assert_eq!(
        x509_pres.action, None,
        "(b) no Open Guide action on CertificateUntrusted"
    );
}

/// `rest-server --append-only` refuses `forget`; Kestic maps that to `ResticFailureKind::AppendOnly`
/// / `ErrorKind::AppendOnly` with its own DE/EN message, while an unreadable file in a folder
/// named `append-only` stays `IncompleteSnapshot`.
#[test]
fn m6_s11_append_only_refuses_forget() {
    let tmp = TempDir::new().expect("tempdir");
    let port = free_loopback_port();
    let data = tmp.path().join("rest-data");
    let restic_bin = latest_restic();
    let repo = copy_template_repo(&restic_bin, &data);
    let addr = format!("127.0.0.1:{port}");
    let mut cmd = Command::new(rest_server_binary());
    cmd.args([
        "--path",
        &data.to_string_lossy(),
        "--listen",
        &addr,
        "--no-auth",
        "--append-only",
    ]);
    let mut server = KillOnDrop::spawn(
        cmd.stdout(Stdio::null()).stderr(Stdio::null()),
        "rest-server",
    );
    let _stream = wait_listening(
        Some(&mut server),
        port,
        Duration::from_secs(5),
        "rest-server",
        String::new,
    );

    let rig = ResticRig::new(tmp.path(), &restic_bin, datetime!(2026-12-01 10:00:00 UTC));
    let dest = Destination::new(
        "AppendOnly",
        DestinationKind::Rest {
            url: format!("http://{addr}"),
            username: None,
        },
    )
    .expect("valid rest dest");
    rig.store
        .set_secret(
            &dest.id,
            &SecretKind::Repo,
            &SecretValue::from_str_secret(&repo.password),
        )
        .expect("store pw");
    let runtime = rig.runtime();

    let src = tmp.path().join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("f.txt"), "one").unwrap();
    let state_dir = tmp.path().join("state");
    let backup = make_backup("AppendOnly", &dest, &src);
    let r1 =
        execute_backup(&backup, &dest, &state_dir, &runtime, None, &[], |_| {}).expect("backup 1");
    assert_eq!(r1.exit_code, 0);

    fs::write(src.join("f.txt"), "two").unwrap();
    let r2 =
        execute_backup(&backup, &dest, &state_dir, &runtime, None, &[], |_| {}).expect("backup 2");
    assert_eq!(r2.exit_code, 0);

    let retention =
        execute_retention(&backup, &dest, &runtime, None, &[]).expect("execute retention");
    let forget = retention.forget.expect("forget ran");
    assert_eq!(
        forget.presentation.kind,
        ResticFailureKind::AppendOnly,
        "append-only forget failure mapped to AppendOnly (exit={}, raw={:?}, logs={:?})",
        forget.exit_code,
        forget.presentation.raw_detail,
        forget.log_lines
    );
    assert_eq!(
        forget.presentation.kind.error_kind(),
        ErrorKind::AppendOnly,
        "ErrorKind::AppendOnly"
    );

    assert_eq!(
        forget.presentation.status,
        RunStatus::Warning,
        "append-only forget status is Warning"
    );
    assert_eq!(
        forget.presentation.action, None,
        "append-only has no recovery action"
    );

    let msg = ErrorKind::AppendOnly.message(None, false);
    assert_eq!(
        msg.english(),
        "The destination only allows appending. Retention cannot remove old snapshots here.",
        "AppendOnly EN text"
    );
    assert_eq!(
        german(msg.msgid),
        "Das Ziel erlaubt nur Anhängen. Die Aufbewahrung kann hier keine alten Snapshots entfernen.",
        "AppendOnly DE text"
    );

    let decoy = classify_exit_for(
        Transport::Other,
        3,
        None,
        vec!["/data/append-only/secret.txt".to_string()],
        "open /data/append-only/secret.txt: permission denied",
    );
    assert!(
        matches!(decoy.kind, ResticFailureKind::IncompleteSnapshot { .. }),
        "folder named append-only with unreadable file stays IncompleteSnapshot"
    );
    assert_eq!(
        decoy.action,
        Some(RecoveryAction::AddToExcludes),
        "IncompleteSnapshot keeps AddToExcludes"
    );
}

/// AC-M6-11-2: wrong repository password across restic 0.18.0 and latest exits 12 and offers
/// `UpdateStoredPassword` with the expected EN/DE messages.
#[test]
fn ac_m6_11_2_wrong_password_exit_12() {
    for (label, bin) in restic_binaries_all(VersionDependent::ExitCodes) {
        let tmp = TempDir::new().expect("tempdir");
        let rig = ResticRig::new(tmp.path(), &bin, datetime!(2026-12-01 10:00:00 UTC));
        let runtime = rig.runtime();
        let state_dir = tmp.path().join("state");

        let repo_dir = tmp.path().join("local-repo");
        let (dest_local, _pw) = rig.local_repo("Local", &repo_dir);
        rig.store
            .set_secret(
                &dest_local.id,
                &SecretKind::Repo,
                &SecretValue::from_str_secret(strong_password()),
            )
            .unwrap();
        let src = tmp.path().join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("a.txt"), "data").unwrap();
        let backup_local = make_backup("Local", &dest_local, &src);

        let res12 = execute_backup(
            &backup_local,
            &dest_local,
            &state_dir,
            &runtime,
            None,
            &[],
            |_| {},
        )
        .expect(label);
        assert_eq!(res12.exit_code, 12, "[{label}] wrong pw -> exit 12");
        assert_eq!(
            res12.presentation.kind,
            ResticFailureKind::WrongPassword,
            "[{label}] exit 12 -> WrongPassword"
        );
        assert_eq!(
            res12.presentation.action,
            Some(RecoveryAction::UpdateStoredPassword),
            "[{label}] exit 12 -> UpdateStoredPassword"
        );
        let m12 = res12.presentation.kind.summary_message();
        assert_eq!(m12.english(), "Saved password does not match");
        assert_eq!(
            german(m12.msgid),
            "Gespeichertes Passwort stimmt nicht überein"
        );
        let a12 = RecoveryAction::UpdateStoredPassword.label_message();
        assert_eq!(a12.english(), "Update Saved Password…");
        assert_eq!(german(a12.msgid), "Gespeichertes Passwort aktualisieren…");
    }
}

/// AC-M6-11-2: unreadable source file across restic 0.18.0 and latest exits 3 (`IncompleteSnapshot`)
/// and offers `AddToExcludes` with the expected EN/DE messages.
#[test]
fn ac_m6_11_2_unreadable_file_exit_3() {
    for (label, bin) in restic_binaries_all(VersionDependent::ExitCodes) {
        let tmp = TempDir::new().expect("tempdir");
        let rig = ResticRig::new(tmp.path(), &bin, datetime!(2026-12-01 10:00:00 UTC));
        let runtime = rig.runtime();
        let state_dir = tmp.path().join("state");

        let repo_dir = tmp.path().join("local-repo");
        let (dest_local, _pw) = rig.local_repo("Local", &repo_dir);
        let src = tmp.path().join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("a.txt"), "data").unwrap();
        let unreadable = src.join("secret.txt");
        fs::write(&unreadable, "no read").unwrap();
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o000)).unwrap();
        let backup_local = make_backup("Local", &dest_local, &src);

        let res3 = execute_backup(
            &backup_local,
            &dest_local,
            &state_dir,
            &runtime,
            None,
            &[],
            |_| {},
        )
        .expect(label);
        fs::set_permissions(&unreadable, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(res3.exit_code, 3, "[{label}] unreadable file -> exit 3");
        assert!(
            matches!(
                res3.presentation.kind,
                ResticFailureKind::IncompleteSnapshot { .. }
            ),
            "[{label}] exit 3 -> IncompleteSnapshot"
        );
        assert_eq!(
            res3.presentation.action,
            Some(RecoveryAction::AddToExcludes),
            "[{label}] exit 3 -> AddToExcludes"
        );
        let m3 = res3.presentation.kind.summary_message();
        assert_eq!(
            m3.english(),
            "Backed up – except some files that Kestic could not read."
        );
        assert_eq!(
            german(m3.msgid),
            "Gesichert – bis auf einige Dateien, die Kestic nicht lesen durfte."
        );
    }
}

/// AC-M6-11-2: empty directory without a restic config across restic 0.18.0 and latest exits 10
/// (`RepositoryMissing`) with no recovery action and the expected EN/DE messages.
#[test]
fn ac_m6_11_2_repository_missing_exit_10() {
    for (label, bin) in restic_binaries_all(VersionDependent::ExitCodes) {
        let tmp = TempDir::new().expect("tempdir");
        let rig = ResticRig::new(tmp.path(), &bin, datetime!(2026-12-01 10:00:00 UTC));
        let runtime = rig.runtime();
        let state_dir = tmp.path().join("state");

        let missing_dir = tmp.path().join("empty-no-repo");
        fs::create_dir_all(&missing_dir).unwrap();
        let missing_dest =
            Destination::new("Missing", DestinationKind::Local { path: missing_dir }).unwrap();
        rig.store
            .set_secret(
                &missing_dest.id,
                &SecretKind::Repo,
                &SecretValue::from_str_secret(strong_password()),
            )
            .unwrap();
        let src = tmp.path().join("src");
        fs::create_dir_all(&src).unwrap();
        fs::write(src.join("a.txt"), "data").unwrap();
        let missing_backup = make_backup("Missing", &missing_dest, &src);

        let res10 = execute_backup(
            &missing_backup,
            &missing_dest,
            &state_dir,
            &runtime,
            None,
            &[],
            |_| {},
        )
        .expect(label);
        assert_eq!(res10.exit_code, 10, "[{label}] missing repo -> exit 10");
        assert_eq!(
            res10.presentation.kind,
            ResticFailureKind::RepositoryMissing,
            "[{label}] exit 10 -> RepositoryMissing"
        );
        assert_eq!(
            res10.presentation.action, None,
            "[{label}] exit 10 -> no action"
        );
        let m10 = res10.presentation.kind.summary_message();
        assert_eq!(m10.english(), "Repository is missing");
        assert_eq!(german(m10.msgid), "Repository fehlt");
    }
}

/// AC-M6-11-2: stopped `rest-server` across restic 0.18.0 and latest maps to
/// `DestinationError::Unreachable`.
#[test]
fn ac_m6_11_2_stopped_rest_server_unreachable() {
    for (label, bin) in restic_binaries_all(VersionDependent::ExitCodes) {
        let tmp = TempDir::new().expect("tempdir");
        let rig = ResticRig::new(tmp.path(), &bin, datetime!(2026-12-01 10:00:00 UTC));
        let runtime = rig.runtime();

        let mut server = RestServerGuard::start_no_auth(&tmp.path().join("stopped-rest"));
        let rest_url = server.url.clone();
        server.stop();
        let dest_stopped = Destination::new(
            "StoppedRest",
            DestinationKind::Rest {
                url: rest_url,
                username: None,
            },
        )
        .unwrap();
        let stopped_err = probe_repository(&dest_stopped, &BackendCredentials::default(), &runtime)
            .expect_err("stopped rest-server must fail");
        assert!(
            matches!(stopped_err, DestinationError::Unreachable(_)),
            "[{label}] stopped rest-server -> Unreachable, got {stopped_err:?}"
        );
    }
}

/// AC-M6-11-2: silent TCP listener across restic 0.18.0 and latest maps to
/// `DestinationError::Unreachable`.
#[test]
fn ac_m6_11_2_silent_tcp_listener_unreachable() {
    for (label, bin) in restic_binaries_all(VersionDependent::ExitCodes) {
        let tmp = TempDir::new().expect("tempdir");
        let rig = ResticRig::new(tmp.path(), &bin, datetime!(2026-12-01 10:00:00 UTC));
        let runtime = rig.runtime();

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let silent_port = listener.local_addr().unwrap().port();
        let dest_silent = Destination::new(
            "Silent",
            DestinationKind::Rest {
                url: format!("http://127.0.0.1:{silent_port}"),
                username: None,
            },
        )
        .unwrap();
        let silent_err = probe_repository(&dest_silent, &BackendCredentials::default(), &runtime)
            .expect_err("silent TCP listener must fail");
        assert!(
            matches!(silent_err, DestinationError::Unreachable(_)),
            "[{label}] silent TCP -> Unreachable, got {silent_err:?}"
        );
        drop(listener);
    }
}

/// AC-M6-11-2: DNS failure (`.invalid`) across restic 0.18.0 and latest maps to
/// `DestinationError::Unreachable`.
#[test]
fn ac_m6_11_2_dns_failure_unreachable() {
    for (label, bin) in restic_binaries_all(VersionDependent::ExitCodes) {
        let tmp = TempDir::new().expect("tempdir");
        let rig = ResticRig::new(tmp.path(), &bin, datetime!(2026-12-01 10:00:00 UTC));
        let runtime = rig.runtime();

        let dest_dns = Destination::new(
            "Dns",
            DestinationKind::Rest {
                url: "http://nonexistent.kestic.invalid:8000".to_string(),
                username: None,
            },
        )
        .unwrap();
        let dns_err = probe_repository(&dest_dns, &BackendCredentials::default(), &runtime)
            .expect_err(".invalid host must fail");
        assert!(
            matches!(dns_err, DestinationError::Unreachable(_)),
            "[{label}] DNS failure -> Unreachable, got {dns_err:?}"
        );
    }
}

/// AC-M6-11-2: `rest-server` with auth and wrong credentials across restic 0.18.0 and latest maps
/// to `DestinationError::AuthFailed`.
#[test]
fn ac_m6_11_2_backend_auth_failed() {
    for (label, bin) in restic_binaries_all(VersionDependent::ExitCodes) {
        let tmp = TempDir::new().expect("tempdir");
        let rig = ResticRig::new(tmp.path(), &bin, datetime!(2026-12-01 10:00:00 UTC));
        let runtime = rig.runtime();

        let auth_server = RestServerGuard::start_with_auth(&tmp.path().join("auth-rest"));
        let dest_auth = Destination::new(
            "Auth",
            DestinationKind::Rest {
                url: auth_server.url,
                username: Some("alice".to_string()),
            },
        )
        .unwrap();
        let bad_creds =
            BackendCredentials::rest(Some(SecretValue::from_str_secret("wrong-server-pw")));
        let auth_err = probe_repository(&dest_auth, &bad_creds, &runtime)
            .expect_err("bad rest-server password must fail");
        assert!(
            matches!(auth_err, DestinationError::AuthFailed(_)),
            "[{label}] bad rest-server password -> AuthFailed, got {auth_err:?}"
        );
    }
}

/// AC-M6-11-2: unknown exit code 42 via fake restic maps to `ResticFailureKind::Unknown` /
/// `ErrorKind::Unknown` with no recovery action and the expected EN/DE messages.
#[test]
fn ac_m6_11_2_unknown_exit_42_fake_restic() {
    let tmp = TempDir::new().expect("tempdir");
    let fake_restic = tmp.path().join("fake-restic");
    fs::write(
        &fake_restic,
        "#!/bin/sh\nif [ \"$1\" = \"version\" ]; then echo \"restic 0.20.0\"; exit 0; fi\necho '{\"message_type\":\"exit_error\",\"code\":42,\"message\":\"Fatal: exotic failure\"}' >&2\nexit 42\n",
    )
    .unwrap();
    fs::set_permissions(&fake_restic, fs::Permissions::from_mode(0o755)).unwrap();

    let rig = ResticRig::new(tmp.path(), &fake_restic, datetime!(2026-12-01 10:00:00 UTC));
    let fake_runtime = rig.runtime();
    let state_dir = tmp.path().join("state");

    let repo_dir = tmp.path().join("local-repo");
    fs::create_dir_all(&repo_dir).unwrap();
    let dest_local = Destination::new("Local", DestinationKind::Local { path: repo_dir }).unwrap();
    rig.store
        .set_secret(
            &dest_local.id,
            &SecretKind::Repo,
            &SecretValue::from_str_secret(strong_password()),
        )
        .unwrap();
    let src = tmp.path().join("src");
    fs::create_dir_all(&src).unwrap();
    fs::write(src.join("a.txt"), "data").unwrap();
    let backup_local = make_backup("Local", &dest_local, &src);

    let res42 = execute_backup(
        &backup_local,
        &dest_local,
        &state_dir,
        &fake_runtime,
        None,
        &[],
        |_| {},
    )
    .expect("fake restic backup");
    assert_eq!(res42.exit_code, 42, "fake restic -> exit 42");
    assert_eq!(
        res42.presentation.kind,
        ResticFailureKind::Unknown { exit_code: 42 },
        "exit 42 -> Unknown(42)"
    );
    assert_eq!(
        res42.presentation.kind.error_kind(),
        ErrorKind::Unknown,
        "exit 42 -> ErrorKind::Unknown"
    );
    assert_eq!(res42.presentation.action, None, "exit 42 -> no action");
    let m42 = res42.presentation.kind.summary_message();
    assert_eq!(m42.english(), "Unknown error (code 42)");
    assert_eq!(german(m42.msgid), "Unbekannter Fehler (Code %1)");
}
