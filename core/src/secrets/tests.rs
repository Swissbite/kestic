// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

use super::*;
use kestic_test_support::password::{assert_no_secret, strong_password};
use tempfile::TempDir;

#[test]
fn secret_value_debug_is_redacted() {
    let pw = strong_password();
    let dbg = format!("{:?}", SecretValue::from_str_secret(&pw));
    assert_no_secret(&dbg, &pw, "SecretValue Debug");
    assert!(dbg.contains("REDACTED"));
}

#[test]
fn in_memory_and_file_secret_store_roundtrip() {
    let dest = DestinationId::generate().expect("dest id");
    let mem = InMemorySecretStore::new();
    let val = SecretValue::from_str_secret(strong_password());
    mem.set_secret(&dest, &SecretKind::Repo, &val).expect("set");
    assert_eq!(
        mem.get_secret(&dest, &SecretKind::Repo).expect("get"),
        Some(val.clone())
    );
    mem.delete_secret(&dest, &SecretKind::Repo).expect("delete");
    assert_eq!(mem.get_secret(&dest, &SecretKind::Repo).expect("get"), None);

    let tmp = TempDir::new().expect("tempdir");
    let file_store = FileSecretStore::new(tmp.path().join("secrets.hex"));
    file_store
        .set_secret(&dest, &SecretKind::Repo, &val)
        .expect("set");
    assert_eq!(
        file_store
            .get_secret(&dest, &SecretKind::Repo)
            .expect("get"),
        Some(val)
    );
    file_store
        .delete_secret(&dest, &SecretKind::Repo)
        .expect("delete");
    assert_eq!(
        file_store
            .get_secret(&dest, &SecretKind::Repo)
            .expect("get"),
        None
    );
}

#[test]
fn file_secret_store_concurrent_writes_and_reads_are_atomic() {
    let tmp = TempDir::new().expect("tempdir");
    let path = tmp.path().join("secrets.hex");
    let store = FileSecretStore::new(&path);
    let keep_id = DestinationId::parse("aaaaaaaa").expect("id1");
    let churn_id = DestinationId::parse("bbbbbbbb").expect("id2");
    let keep_val = SecretValue::from_str_secret("keep-secret-value".to_string());
    let churn_val = SecretValue::from_str_secret("churn-secret-value".to_string());
    store
        .set_secret(&keep_id, &SecretKind::Repo, &keep_val)
        .expect("seed keep");

    std::thread::scope(|scope| {
        let p1 = path.clone();
        let k1 = keep_id.clone();
        let v1 = keep_val.clone();
        scope.spawn(move || {
            let s1 = FileSecretStore::new(p1);
            for _ in 0..40 {
                s1.set_secret(&k1, &SecretKind::Repo, &v1)
                    .expect("writer 1 set");
            }
        });
        let p2 = path.clone();
        let c2 = churn_id.clone();
        let v2 = churn_val.clone();
        scope.spawn(move || {
            let s2 = FileSecretStore::new(p2);
            for _ in 0..40 {
                s2.set_secret(&c2, &SecretKind::Repo, &v2)
                    .expect("writer 2 set");
                s2.delete_secret(&c2, &SecretKind::Repo)
                    .expect("writer 2 delete");
            }
        });
        let p3 = path.clone();
        let k3 = keep_id.clone();
        let v3 = keep_val.clone();
        scope.spawn(move || {
            let s3 = FileSecretStore::new(p3);
            for _ in 0..80 {
                let got = s3.get_secret(&k3, &SecretKind::Repo).expect("reader get");
                assert_eq!(got, Some(v3.clone()));
            }
        });
    });

    assert_eq!(
        store
            .get_secret(&keep_id, &SecretKind::Repo)
            .expect("final keep"),
        Some(keep_val)
    );
    assert_eq!(
        store
            .get_secret(&churn_id, &SecretKind::Repo)
            .expect("final churn"),
        None
    );
}
