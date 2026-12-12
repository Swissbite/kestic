// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! M6-S51 in `core`: the repository format version read from `restic cat config`, stored next to
//! the repository ID in `history.db`, and the migration that adds it.

use crate::common;
use common::VersionDependent;

use kestic_core::destination::credentials::BackendCredentials;
use kestic_core::destination::repo_identity::RepositoryId;
use kestic_core::destination::{DestinationSetupMode, prepare_repository};
use kestic_core::migrations::{history_migrations, run_migrations};
use kestic_core::model::{Destination, DestinationId, DestinationKind};
use kestic_core::run::history::RunHistory;
use kestic_core::secrets::SecretValue;
use kestic_test_support::password::strong_password;
use rusqlite::Connection;
use time::macros::datetime;

const ID: &str = "f9af3b260d9f251571b1074e58c999b6da2de7fa3ab782d66ce1cce5340361d3";

fn config(extra: &str) -> String {
    format!("{{\"version\":2,\"id\":\"{ID}\",\"chunker_polynomial\":\"3d3a4b5c6d7e8f\"{extra}}}")
}

/// AC-M6-51-1 (b): `restic cat config` names the format version, 1 or 2.
#[test]
fn ac_m6_51_1_version_is_read_from_cat_config() {
    let v2 = RepositoryId::from_cat_config(&config("")).expect("config");
    assert_eq!(v2.format_version(), Some(2), "(b) version 2");
    let v1 = RepositoryId::from_cat_config(&config("").replace("\"version\":2", "\"version\":1"))
        .expect("config");
    assert_eq!(v1.format_version(), Some(1), "(b) version 1");
}

/// AC-M6-51-1 (b): a missing or unusable `version` stores no version and does not refuse the
/// repository.
#[test]
fn ac_m6_51_1_odd_version_is_none_not_an_error() {
    let cases = [
        (config("").replace("\"version\":2,", ""), "no field"),
        (
            config("").replace("\"version\":2", "\"version\":\"2\""),
            "text",
        ),
        (
            config("").replace("\"version\":2", "\"version\":300"),
            "too large",
        ),
        (
            config("").replace("\"version\":2", "\"version\":-1"),
            "negative",
        ),
        (
            config("").replace("\"version\":2", "\"version\":null"),
            "null",
        ),
        (
            config("").replace("\"version\":2", "\"version\":2.5"),
            "fraction",
        ),
        (config("").replace("\"version\":2", "\"version\":0"), "zero"),
    ];
    for (text, what) in cases {
        let id = RepositoryId::from_cat_config(&text).unwrap_or_else(|e| panic!("{what}: {e}"));
        assert_eq!(id.as_str(), ID, "{what}: the ID is still read");
        assert_eq!(id.format_version(), None, "(b) {what}: no version");
    }
}

/// AC-M6-51-1 (b): the version is stored with the ID and read back; the version does not make
/// two IDs unequal.
#[test]
fn ac_m6_51_1_version_is_stored_with_the_id() {
    let dir = tempfile::tempdir().expect("tempdir");
    let history = RunHistory::open(dir.path()).expect("history");
    let dest = DestinationId::parse("abcd2345").expect("id");
    let id = RepositoryId::from_cat_config(&config("")).expect("config");
    history.set_repository_id(&dest, &id).expect("store");
    let stored = history.repository_id(&dest).expect("read").expect("stored");
    assert_eq!(stored.format_version(), Some(2), "(b) version stored");
    assert_eq!(stored.as_str(), ID, "(a) ID stored");
    let plain = RepositoryId::parse(ID).expect("id");
    assert_eq!(stored, plain, "the version is no part of the comparison");
    history.set_repository_id(&dest, &plain).expect("store");
    let again = history.repository_id(&dest).expect("read").expect("stored");
    assert_eq!(
        again.format_version(),
        None,
        "(b) a later ID without version clears it"
    );
    history.forget_repository_id(&dest).expect("forget");
    assert!(
        history.repository_id(&dest).expect("read").is_none(),
        "forgotten"
    );
}

/// AC-M6-51-1: a database from before the column (schema version 5, a stored ID) is migrated:
/// (a) the column `repo_version` is added, (b) the other data stays, and (c) the ID reads back
/// without a version.
#[test]
fn ac_m6_51_1_old_database_gets_the_column() {
    let dir = tempfile::tempdir().expect("tempdir");
    let dest = "abcd2345";
    {
        let mut conn = Connection::open(dir.path().join("history.db")).expect("open");
        let old = &history_migrations()[..5];
        run_migrations(&mut conn, old).expect("old schema");
        let has_column = |conn: &Connection| {
            conn.prepare("PRAGMA table_info(destination_state)")
                .expect("pragma")
                .query_map([], |r| r.get::<_, String>(1))
                .expect("rows")
                .any(|c| c.expect("name") == "repo_version")
        };
        assert!(!has_column(&conn), "the old schema has no repo_version");
        conn.execute(
            "INSERT INTO destination_state (destination_id, last_prune_at_unix, repo_id)
             VALUES (?1, 1234, ?2)",
            rusqlite::params![dest, ID],
        )
        .expect("old row");
    }
    let history = RunHistory::open(dir.path()).expect("migrate");
    let conn = Connection::open(dir.path().join("history.db")).expect("open");
    let columns: Vec<String> = conn
        .prepare("PRAGMA table_info(destination_state)")
        .expect("pragma")
        .query_map([], |r| r.get(1))
        .expect("rows")
        .map(|c| c.expect("name"))
        .collect();
    assert!(
        columns.contains(&"repo_version".to_string()),
        "(a) column added: {columns:?}"
    );
    let (prune, version): (i64, Option<i64>) = conn
        .query_row(
            "SELECT last_prune_at_unix, repo_version FROM destination_state WHERE destination_id = ?1",
            [dest],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .expect("row");
    assert_eq!(prune, 1234, "(b) the other data stays");
    assert_eq!(version, None, "(c) no version yet");
    let id = history
        .repository_id(&DestinationId::parse(dest).expect("id"))
        .expect("read")
        .expect("ID kept");
    assert_eq!(id.as_str(), ID, "(b) the ID stays");
    assert_eq!(id.format_version(), None, "(c) read back without version");
}

/// AC-M6-51-1 (a): a `repo_version` that is no usable integer does not hide the stored ID.
#[test]
fn ac_m6_51_1_odd_stored_version_keeps_the_id() {
    let dir = tempfile::tempdir().expect("tempdir");
    let history = RunHistory::open(dir.path()).expect("history");
    let dest = DestinationId::parse("abcd2345").expect("id");
    let id = RepositoryId::parse(ID).expect("id");
    history.set_repository_id(&dest, &id).expect("store");
    let conn = Connection::open(dir.path().join("history.db")).expect("open");
    for odd in ["'abc'", "2.5", "0", "-3", "300"] {
        conn.execute(
            &format!("UPDATE destination_state SET repo_version = {odd}"),
            [],
        )
        .expect("odd value");
        let stored = history
            .repository_id(&dest)
            .unwrap_or_else(|e| panic!("{odd}: {e}"))
            .unwrap_or_else(|| panic!("{odd}: the ID is kept"));
        assert_eq!(stored.as_str(), ID, "(a) {odd}: ID kept");
        assert_eq!(stored.format_version(), None, "(b) {odd}: no version");
    }
}

/// AC-M6-51-1 (b): a repository created by `init` has its format version read right after, as
/// `init --json` does not name it.
#[test]
fn ac_m6_51_1_init_reads_the_version() {
    for (label, restic_bin) in common::restic_binaries_all(VersionDependent::RepositoryFormat) {
        let dir = tempfile::tempdir().expect("tempdir");
        let repo_dir = dir.path().join("repo");
        std::fs::create_dir_all(&repo_dir).expect("mkdir");
        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 10:00:00 UTC));
        let dest =
            Destination::new("Local", DestinationKind::Local { path: repo_dir }).expect("dest");
        let pw = SecretValue::from_str_secret(strong_password());
        let prepared = prepare_repository(
            &dest,
            DestinationSetupMode::InitNew,
            &pw,
            &BackendCredentials::none(),
            &rig.runtime(),
        )
        .unwrap_or_else(|e| panic!("{label}: init failed: {e}"));
        let id = prepared.repository_id.expect("ID from init");
        assert_eq!(id.as_str().len(), 64, "{label}: (a) ID");
        assert_eq!(id.format_version(), Some(2), "{label}: (b) version");
    }
}
