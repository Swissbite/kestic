// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S04: metadata snapshots in a real repository (temp
//! repositories): the retention of the metadata series across computers, the backup retention
//! leaving it alone, the key IDs in the document, and the history database from before.

use crate::common;
use common::VersionDependent;

use kestic_core::backup::{BackupRunError, execute_retention};
use kestic_core::keys::list::KeyList;
use kestic_core::meta_snapshot::{
    MetaDocument, MetaWriteAccess, MetaWriteRun, execute_meta_write, old_daily_key,
    parse_meta_document,
};
use kestic_core::migrations::{history_migrations, run_migrations};
use kestic_core::model::{Backup, Destination, KeepCount, RetentionPolicy, Source};
use kestic_core::provider::ResolvedRestic;
use kestic_core::run::history::RunHistory;
use kestic_test_support::password::strong_password;
use kestic_test_support::tools::{assert_has_flag_pair, install_args_spy, write_executable};
use rusqlite::Connection;
use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;
use time::macros::datetime;

struct Scenario {
    dir: TempDir,
    rig: common::ResticRig,
    dest: Destination,
    password: String,
    repo_dir: PathBuf,
    src_dir: PathBuf,
    b1: Backup,
    label: &'static str,
}

impl Scenario {
    fn new(label: &'static str, restic_bin: &Path) -> Self {
        let dir = TempDir::new().expect("tempdir");
        let repo_dir = dir.path().join("repo");
        let src_dir = dir.path().join("src");
        fs::create_dir_all(&src_dir).expect("mkdir src");
        fs::write(src_dir.join("data.txt"), b"meta snapshot").expect("write data");
        let rig =
            common::ResticRig::new(dir.path(), restic_bin, datetime!(2026-12-02 09:00:00 UTC));
        let (dest, password) = rig.local_repo("Meta", &repo_dir);
        let b1 = Backup::new("b1", Source::folder(&src_dir), dest.id.clone()).expect("b1");
        Self {
            dir,
            rig,
            dest,
            password,
            repo_dir,
            src_dir,
            b1,
            label,
        }
    }

    fn restic_with(&self, password: &str) -> Command {
        let mut cmd = Command::new(&self.rig.resolved.binary);
        cmd.arg("-r")
            .arg(&self.repo_dir)
            .env("RESTIC_PASSWORD", password)
            .env("RESTIC_CACHE_DIR", &self.rig.cache_dir)
            .env("TZ", "UTC");
        cmd
    }

    fn restic(&self) -> Command {
        self.restic_with(&self.password)
    }

    fn run_ok(&self, mut cmd: Command, what: &str) -> String {
        let out = cmd.output().unwrap_or_else(|e| panic!("spawn {what}: {e}"));
        assert!(
            out.status.success(),
            "{}: {what} failed: {}",
            self.label,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).into_owned()
    }

    /// A metadata snapshot of `b1` written by hand from computer `host` at `time` (UTC).
    fn foreign_meta_snapshot(&self, host: &str, time: &str) {
        let mut cmd = self.restic();
        cmd.args([
            "backup",
            "--stdin",
            "--stdin-filename",
            "kestic-meta.json",
            "--host",
            host,
            "--time",
            time,
            "--tag",
            &self.b1.meta_tag(),
        ])
        .stdin(std::process::Stdio::piped());
        let mut child = cmd.spawn().expect("spawn restic backup --stdin");
        {
            use std::io::Write;
            let mut stdin = child.stdin.take().expect("stdin");
            stdin.write_all(b"{}\n").expect("write stdin");
        }
        let out = child.wait_with_output().expect("wait restic");
        assert!(
            out.status.success(),
            "{}: restic backup --stdin failed: {}",
            self.label,
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// A regular snapshot of `b1` at `time` (UTC).
    fn backup_snapshot(&self, time: &str) {
        let mut cmd = self.restic();
        cmd.args(["backup", "--time", time, "--tag", &self.b1.tag()])
            .arg(&self.src_dir);
        self.run_ok(cmd, "restic backup");
    }

    /// IDs of the snapshots carrying `tag`.
    fn ids_with_tag(&self, tag: &str) -> BTreeSet<String> {
        let mut cmd = self.restic();
        cmd.args(["snapshots", "--json", "--no-lock", "--tag", tag]);
        let out = self.run_ok(cmd, "restic snapshots");
        let list: Vec<serde_json::Value> = serde_json::from_str(out.trim()).expect("snapshots");
        list.iter()
            .filter_map(|s| s["id"].as_str().map(str::to_string))
            .collect()
    }

    /// The document of the newest metadata snapshot of `b1`.
    fn dump_latest(&self) -> Vec<u8> {
        let mut cmd = self.restic();
        cmd.args([
            "dump",
            "--tag",
            &self.b1.meta_tag(),
            "latest",
            "kestic-meta.json",
        ]);
        let out = cmd.output().expect("spawn restic dump");
        assert!(
            out.status.success(),
            "{}: restic dump failed: {}",
            self.label,
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    }

    fn spy(&self) -> (ResolvedRestic, PathBuf) {
        let (script, log) =
            install_args_spy(self.dir.path(), "restic-spy", &self.rig.resolved.binary);
        wait_until_executable(&script, "version");
        (
            ResolvedRestic {
                binary: script,
                version: self.rig.resolved.version.clone(),
            },
            log,
        )
    }

    fn write_meta(
        &self,
        resolved: &ResolvedRestic,
        recovery_kit_key_id: Option<&str>,
        may_forget: bool,
    ) -> MetaWriteRun {
        let runtime = self.rig.runtime_with(resolved);
        let allow = move || may_forget;
        execute_meta_write(
            &self.b1,
            &self.dest,
            &MetaWriteAccess {
                runtime: &runtime,
                cancel: None,
                extra_env: &[],
                recovery_kit_key_id,
                may_forget: &allow,
            },
        )
    }

    /// The repository's keys as seen with `password`.
    fn key_list(&self, password: &str) -> KeyList {
        let mut cmd = self.restic_with(password);
        cmd.args(["key", "list", "--json", "--no-lock"]);
        let out = self.run_ok(cmd, "restic key list");
        KeyList::parse(out.trim()).expect("key list")
    }

    /// Adds a second key with `password` and returns its ID.
    fn add_key(&self, password: &str) -> String {
        let before = self.key_list(&self.password);
        let pw_file = self.dir.path().join("new-password");
        fs::write(&pw_file, password).expect("write password file");
        let mut cmd = self.restic();
        cmd.args(["key", "add", "--new-password-file"])
            .arg(&pw_file);
        self.run_ok(cmd, "restic key add");
        let after = self.key_list(&self.password);
        let new = after.new_since(&before);
        assert_eq!(new.len(), 1, "{}: exactly one key added", self.label);
        new[0].id.to_string()
    }
}

fn wait_until_executable(script: &Path, arg: &str) {
    kestic_test_support::wait::wait_until_within(
        std::time::Duration::from_secs(5),
        "the spy runs",
        || Command::new(script).arg(arg).output().is_ok(),
    );
}

fn spy_calls(log: &Path) -> Vec<Vec<String>> {
    fs::read_to_string(log)
        .unwrap_or_default()
        .lines()
        .map(|l| l.split_whitespace().map(str::to_string).collect())
        .collect()
}

fn assert_written(run: &MetaWriteRun, label: &str) -> MetaDocument {
    if let Some(err) = &run.error {
        let detail = match err {
            BackupRunError::Runner(e) => e.to_string(),
            other => other.to_string(),
        };
        panic!("{label}: metadata write failed: {detail}");
    }
    run.written.clone().expect("document written")
}

/// AC-M6-04-3: twelve metadata snapshots of `b1`, six from computer `alt` and six from `neu`,
/// then a metadata run with its `forget --tag kestic-meta:b1 --group-by tags --keep-last 10`:
/// (a) exactly 10 metadata snapshots remain across both computers, (b) the argv of `forget`
/// holds `--group-by tags`.
#[test]
fn ac_m6_04_3_meta_retention_keeps_last_ten_across_hosts() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let sc = Scenario::new(label, &restic_bin);
        for day in 1..=6 {
            sc.foreign_meta_snapshot("alt", &format!("2026-11-{day:02} 10:00:00"));
            sc.foreign_meta_snapshot("neu", &format!("2026-11-{:02} 10:00:00", day + 10));
        }
        let (spy, log) = sc.spy();

        let run = sc.write_meta(&spy, None, true);
        assert_written(&run, label);
        assert!(!run.forget_failed, "{label}: forget succeeded");

        let remaining = sc.ids_with_tag(&sc.b1.meta_tag());
        assert_eq!(
            remaining.len(),
            10,
            "{label}: (a) exactly ten metadata snapshots remain: {remaining:?}"
        );
        let calls = spy_calls(&log);
        let forget = calls
            .iter()
            .find(|c| c.iter().any(|a| a == "forget"))
            .unwrap_or_else(|| panic!("{label}: a forget call: {calls:?}"));
        assert_has_flag_pair(forget, "--group-by", "tags");
        assert_has_flag_pair(forget, "--tag", &sc.b1.meta_tag());
        assert_has_flag_pair(forget, "--keep-last", "10");
    }
}

/// AC-M6-04-4: the regular retention of `b1` (`forget --tag kestic:b1 --group-by tags`,
/// keep the last snapshot) leaves every metadata snapshot of `b1` in place.
#[test]
fn ac_m6_04_4_backup_retention_spares_meta_snapshots() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let mut sc = Scenario::new(label, &restic_bin);
        sc.b1.retention = RetentionPolicy {
            keep_last: Some(KeepCount::Count(1)),
            ..RetentionPolicy::empty()
        };
        for day in 1..=3 {
            sc.backup_snapshot(&format!("2026-11-{day:02} 12:00:00"));
            sc.foreign_meta_snapshot("alt", &format!("2026-11-{day:02} 12:30:00"));
        }
        let meta_before = sc.ids_with_tag(&sc.b1.meta_tag());

        let runtime = sc.rig.runtime();
        let retention = execute_retention(&sc.b1, &sc.dest, &runtime, None, &[("TZ", "UTC")])
            .unwrap_or_else(|e| panic!("{label}: retention failed: {e}"));
        assert!(retention.succeeded(), "{label}: retention succeeded");

        assert_eq!(
            sc.ids_with_tag(&sc.b1.tag()).len(),
            1,
            "{label}: the retention removed the older backup snapshots"
        );
        assert_eq!(
            sc.ids_with_tag(&sc.b1.meta_tag()),
            meta_before,
            "{label}: every metadata snapshot stays"
        );
    }
}

/// AC-M6-04-9: a destination with a daily and a recovery key: (a) the document holds both key
/// IDs; (b) opened with the recovery passphrase on another computer, the document names the
/// old daily key, so it can be told apart from the other keys.
#[test]
fn ac_m6_04_9_meta_snapshot_names_daily_and_recovery_key() {
    for (label, restic_bin) in common::restic_binaries_all(VersionDependent::KeyList) {
        let sc = Scenario::new(label, &restic_bin);
        let daily_id = sc.key_list(&sc.password).current().id.clone();
        let recovery_password = strong_password();
        let recovery_id = sc.add_key(&recovery_password);

        let run = sc.write_meta(&sc.rig.resolved, Some(&recovery_id), true);
        assert_written(&run, label);
        let document = parse_meta_document(&sc.dump_latest(), &sc.b1.id).expect("document");
        assert_eq!(
            document
                .keys
                .daily_key_id
                .as_ref()
                .map(kestic_core::model::KeyId::as_str),
            Some(daily_id.as_str()),
            "{label}: (a) the daily key ID"
        );
        assert_eq!(
            document
                .keys
                .recovery_key_id
                .as_ref()
                .map(kestic_core::model::KeyId::as_str),
            Some(recovery_id.as_str()),
            "{label}: (a) the recovery key ID"
        );

        let seen_by_b = sc.key_list(&recovery_password);
        let old = old_daily_key(std::slice::from_ref(&document), &seen_by_b)
            .map(|entry| entry.id.clone());
        assert_eq!(
            old.as_ref().map(kestic_core::model::KeyId::as_str),
            Some(daily_id.as_str()),
            "{label}: (b) instance B recognises the old daily key"
        );
    }
}

/// AC-M6-04-1 (b): when restic reads no document (stdin closed, exit code 3 and an empty
/// snapshot), the write (a) does not count as written and (b) reports the failure.
#[test]
fn ac_m6_04_1_empty_read_is_no_written_document() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let sc = Scenario::new(label, &restic_bin);
        let closed = sc.dir.path().join("restic-closed-stdin");
        write_executable(
            &closed,
            &format!(
                "#!/bin/sh\nexec '{}' \"$@\" </dev/null\n",
                sc.rig.resolved.binary.display()
            ),
        );
        wait_until_executable(&closed, "version");
        let resolved = ResolvedRestic {
            binary: closed,
            version: sc.rig.resolved.version.clone(),
        };

        let run = sc.write_meta(&resolved, None, true);
        assert!(
            run.written.is_none(),
            "{label}: (a) nothing counts as written"
        );
        assert!(run.error.is_some(), "{label}: (b) the failure is reported");
    }
}

/// AC-M6-04-8 (a): a history database from before the metadata snapshots (schema version 7, a
/// destination state) is migrated: (a) it records no written document, so every backup counts as
/// «Metadaten ausstehend», and the other data stays.
#[test]
fn ac_m6_04_8_old_history_database_records_no_written_document() {
    let dir = tempfile::tempdir().expect("tempdir");
    let dest = "abcd2345";
    {
        let mut conn = Connection::open(dir.path().join("history.db")).expect("open");
        run_migrations(&mut conn, &history_migrations()[..7]).expect("old schema");
        let tables: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table'")
            .expect("tables")
            .query_map([], |r| r.get(0))
            .expect("rows")
            .map(|t| t.expect("name"))
            .collect();
        assert!(
            !tables.contains(&"meta_state".to_string()),
            "the old schema has no meta_state: {tables:?}"
        );
        conn.execute(
            "INSERT INTO destination_state (destination_id, last_prune_at_unix) VALUES (?1, 1234)",
            [dest],
        )
        .expect("old row");
    }

    let history = RunHistory::open(dir.path()).expect("migrate");
    assert_eq!(
        history.meta_states().expect("meta states"),
        Vec::new(),
        "(a) no written document recorded"
    );
    let conn = Connection::open(dir.path().join("history.db")).expect("open");
    let prune: i64 = conn
        .query_row(
            "SELECT last_prune_at_unix FROM destination_state WHERE destination_id = ?1",
            [dest],
            |r| r.get(0),
        )
        .expect("old row kept");
    assert_eq!(prune, 1234, "the other data stays");
}
