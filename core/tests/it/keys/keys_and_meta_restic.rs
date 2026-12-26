// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Real-restic integration tests for keys, recovery kits, password changes, and metadata
//! snapshots (M6-S02, M6-S04, M6-S38, M7-#386, M9-#478).

use crate::common;
use common::{ResticRig, VersionDependent, execute_backup};

use kestic_core::backup::{BackupRunError, execute_retention};
use kestic_core::clock::FakeClock;
use kestic_core::destination::credentials::BackendCredentials;
use kestic_core::keys::files::{FlowKind, KeyRuntimeDir};
use kestic_core::keys::flow::{
    ExpectedRole, KeyFlow, KeyFlowDeps, KeyFlowError, KeyFlowLimits, RemovalGrant, Staying,
    StayingAccess,
};
use kestic_core::keys::list::{KeyList, created_plausible};
use kestic_core::keys::recovery_kit::{TestKitOutcome, TestRecoveryKitDeps, run_test_recovery_kit};
use kestic_core::keys::secret_text::SecretText;
use kestic_core::meta_snapshot::{
    MetaDocument, MetaWriteAccess, MetaWriteRun, execute_meta_write, old_daily_key,
    parse_meta_document,
};
use kestic_core::migrations::{history_migrations, run_migrations};
use kestic_core::model::{
    Backup, Destination, DestinationId, DestinationKind, KeepCount, ResticProvider,
    RetentionPolicy, RunStatus, Source,
};
use kestic_core::provider::{ResolvedRestic, resolve_and_check};
use kestic_core::run::history::RunHistory;
use kestic_core::secrets::{SecretError, SecretKind, SecretStore, SecretValue};
use kestic_test_support::password::strong_password;
use kestic_test_support::repo_template::{add_test_key, copy_template_repo_with_passwords};
use kestic_test_support::tools::{
    assert_has_flag_pair, install_args_spy, short_tempdir, write_executable,
};
use rusqlite::Connection;
use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;
use tempfile::TempDir;
use time::macros::datetime;

struct Repo {
    _dir: tempfile::TempDir,
    rig: ResticRig,
    destination: Destination,
    password: String,
    repo: PathBuf,
    runtime: PathBuf,
    dir: PathBuf,
}

fn repo(restic: &Path) -> Repo {
    let dir = kestic_test_support::tools::short_tempdir("kestic-keyflow-real");
    let rig = ResticRig::new(
        dir.path(),
        restic,
        time::macros::datetime!(2026-11-27 12:00 UTC),
    );
    let repo = dir.path().join("repo");
    let (destination, password) = rig.local_repo("real", &repo);
    let runtime = dir.path().join("run");
    fs::create_dir(&runtime).expect("runtime");
    fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700)).expect("chmod");
    Repo {
        dir: dir.path().to_path_buf(),
        _dir: dir,
        rig,
        destination,
        password,
        repo,
        runtime,
    }
}

impl Repo {
    fn flow(&self) -> KeyFlow<'_> {
        let deps = KeyFlowDeps {
            resolved: &self.rig.resolved,
            kestic_binary: &self.rig.helper,
            secret_store: &self.rig.store,
            clock: &self.rig.clock,
            cache_dir: Some(&self.rig.cache_dir),
            runtime_dir: KeyRuntimeDir::open(Some(self.runtime.as_os_str())).expect("runtime"),
            limits: KeyFlowLimits::default(),
            ssh_config: None,
        };
        KeyFlow::new(deps, &self.destination).expect("flow")
    }

    /// Runs restic directly with `password` in a file.
    fn restic(&self, password: &[u8], args: &[&str]) -> Output {
        let file = self.dir.join("direct.pw");
        fs::write(&file, password).expect("password file");
        let out = Command::new(&self.rig.resolved.binary)
            .arg("-r")
            .arg(&self.repo)
            .arg("--password-file")
            .arg(&file)
            .args(args)
            .env("RESTIC_CACHE_DIR", &self.rig.cache_dir)
            .output()
            .expect("run restic");
        fs::remove_file(&file).expect("remove password file");
        out
    }

    fn list(&self, password: &[u8], hint: Option<&str>) -> KeyList {
        let mut args = vec!["key", "list", "--json"];
        if let Some(h) = hint {
            args.extend(["--key-hint", h]);
        }
        let out = self.restic(password, &args);
        assert!(
            out.status.success(),
            "key list: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        KeyList::parse(&String::from_utf8_lossy(&out.stdout)).expect("key list")
    }

    fn opens(&self, password: &[u8]) -> Option<i32> {
        self.restic(password, &["snapshots", "--json"])
            .status
            .code()
    }
}

fn kit(text: &str) -> SecretText {
    SecretText::from_string(text.to_owned())
}

/// AC-M6-02-7 (a): after a kit was added through the engine, changing the Alltags password with
/// `key passwd` leaves the passphrase working: the old Alltags password gives exit 12, the kit
/// key keeps its ID and data, and `--key-hint <kit>` with the passphrase marks it current.
#[test]
fn ac_m6_02_7_passphrase_survives_key_passwd() {
    for (label, restic) in common::restic_binaries_all(VersionDependent::KeyList) {
        let r = repo(&restic);
        let first_text = strong_password();
        let passphrase = kit(&first_text);
        let flow = r.flow();
        let kit = flow
            .create_recovery_key(&passphrase, true)
            .unwrap_or_else(|e| panic!("{label}: kit: {}", common::flow_error_kind(&e)))
            .entry;
        flow.finish().expect("finish");
        let p = first_text.as_bytes();

        let new_daily = r.dir.join("new-daily.pw");
        fs::write(&new_daily, strong_password()).expect("write");
        let passwd = r.restic(
            r.password.as_bytes(),
            &[
                "key",
                "passwd",
                "--new-password-file",
                &new_daily.to_string_lossy(),
            ],
        );
        assert!(passwd.status.success(), "{label}: key passwd");

        assert_eq!(r.opens(p), Some(0), "{label}: (a) passphrase still opens");
        assert_eq!(
            r.opens(r.password.as_bytes()),
            Some(12),
            "{label}: old Alltags password"
        );
        let after = r.list(p, Some(kit.id.as_str()));
        let listed = after.get(kit.id.as_str()).expect("kit key still listed");
        assert_eq!(listed.owner, kit.owner, "{label}: same owner");
        assert_eq!(listed.created, kit.created, "{label}: same creation");
        assert_eq!(
            after.current().id,
            kit.id,
            "{label}: hint marks the kit current"
        );
    }
}

/// AC-M6-02-13: `key list --json` marks the key that opened the repository as `current` in
/// both versions, and the recorded `created` of a new key is plausible against a fresh list.
#[test]
fn ac_m6_02_13_current_marker_in_both_versions() {
    for (label, restic) in
        common::restic_binaries_all(VersionDependent::AcceptanceCriterion("AC-M6-02-13"))
    {
        let r = repo(&restic);
        let marker_text = strong_password();
        let passphrase = kit(&marker_text);
        let kit = r
            .flow()
            .create_recovery_key(&passphrase, true)
            .unwrap_or_else(|e| panic!("{label}: kit: {}", common::flow_error_kind(&e)))
            .entry;
        let by_daily = r.list(r.password.as_bytes(), None);
        let by_kit = r.list(marker_text.as_bytes(), None);
        assert_ne!(
            by_daily.current().id,
            kit.id,
            "{label}: daily password marks its key"
        );
        assert_eq!(
            by_kit.current().id,
            kit.id,
            "{label}: passphrase marks the kit"
        );
        let fresh = by_daily.get(kit.id.as_str()).expect("listed");
        assert!(
            created_plausible(&kit.created, &fresh.created),
            "{label}: created plausible"
        );
    }
}

/// AC-M6-02-14 (a): renewing a kit on the engine with real restic removes the old recovery key
/// only after the new one is proven: the old ID is gone, the Alltags key still opens, the old
/// passphrase gives exit 12 and the new one opens.
#[test]
fn ac_m6_02_14_real_restic_remove_leaves_proven_key() {
    for (label, restic) in common::restic_binaries_all(VersionDependent::KeyList) {
        let r = repo(&restic);
        let old_text = strong_password();
        let old = kit(&old_text);
        let old_kit = r
            .flow()
            .create_recovery_key(&old, true)
            .unwrap_or_else(|e| panic!("{label}: first kit: {}", common::flow_error_kind(&e)))
            .entry;
        let daily_id = r.list(r.password.as_bytes(), None).current().id.clone();

        let flow = r.flow();
        let new_text = strong_password();
        let new = kit(&new_text);
        let added = flow
            .add_key(&new, FlowKind::CreateRecoveryKit, 1)
            .expect("added");
        let proven = flow.prove(&added, &new).expect("proven");
        let secured = flow.confirm_recovery_kit(&added, true).expect("confirmed");
        let grant = RemovalGrant::new(&added, &proven, &secured).expect("grant");
        flow.remove_key(
            &grant,
            old_kit.id.as_str(),
            &ExpectedRole::RecoveryKey {
                owner: &old_kit.owner,
                created: &old_kit.created,
            },
            &[
                Staying {
                    id: added.entry().id.clone(),
                    access: StayingAccess::Secret(&new),
                },
                Staying {
                    id: daily_id.clone(),
                    access: StayingAccess::Stored,
                },
            ],
            &[],
        )
        .unwrap_or_else(|e| panic!("{label}: removal: {}", common::flow_error_kind(&e)));

        let after = r.list(r.password.as_bytes(), None);
        assert!(
            after.get(old_kit.id.as_str()).is_none(),
            "{label}: (a) old kit gone"
        );
        assert_eq!(
            after.current().id,
            daily_id,
            "{label}: (a) Alltags key opens"
        );
        assert_eq!(
            r.opens(old_text.as_bytes()),
            Some(12),
            "{label}: old passphrase exit 12"
        );
        assert_eq!(
            r.opens(new_text.as_bytes()),
            Some(0),
            "{label}: new passphrase opens"
        );
    }
}

/// AC-M6-02-14 (b): a staying key is proven by its identity, not by its password: with two keys
/// sharing the Alltags password, (a) a staying key named with a password that opens other keys
/// but not it refuses the removal and leaves the old kit, and (b) the twin key named with that
/// password is proven, so the old kit goes and the twin stays.
#[test]
fn ac_m6_02_14_staying_proof_is_bound_to_key_identity() {
    for (label, restic) in common::restic_binaries_all(VersionDependent::KeyList) {
        let r = repo(&restic);
        let old_text = strong_password();
        let old = kit(&old_text);
        let old_kit = r
            .flow()
            .create_recovery_key(&old, true)
            .unwrap_or_else(|e| panic!("{label}: first kit: {}", common::flow_error_kind(&e)))
            .entry;
        let before = r.list(r.password.as_bytes(), None);
        let twin_file = r.dir.join("twin.pw");
        fs::write(&twin_file, &r.password).expect("twin password");
        let out = r.restic(
            r.password.as_bytes(),
            &[
                "key",
                "add",
                "--new-password-file",
                &twin_file.to_string_lossy(),
            ],
        );
        fs::remove_file(&twin_file).expect("remove twin password");
        assert!(out.status.success(), "{label}: twin key added");
        let twin = r
            .list(r.password.as_bytes(), None)
            .new_since(&before)
            .first()
            .map(|e| e.id.clone())
            .expect("twin key");

        let flow = r.flow();
        let new_text = strong_password();
        let new = kit(&new_text);
        let added = flow
            .add_key(&new, FlowKind::CreateRecoveryKit, 1)
            .expect("added");
        let proven = flow.prove(&added, &new).expect("proven");
        let secured = flow.confirm_recovery_kit(&added, true).expect("confirmed");
        let grant = RemovalGrant::new(&added, &proven, &secured).expect("grant");
        let role = ExpectedRole::RecoveryKey {
            owner: &old_kit.owner,
            created: &old_kit.created,
        };
        let daily = SecretText::from_string(r.password.clone());
        let refused = flow.remove_key(
            &grant,
            old_kit.id.as_str(),
            &role,
            &[Staying {
                id: added.entry().id.clone(),
                access: StayingAccess::Secret(&daily),
            }],
            &[],
        );
        assert_eq!(
            refused.err(),
            Some(KeyFlowError::ProofFailed),
            "{label}: (a) proof of another key refused"
        );
        assert!(
            r.list(r.password.as_bytes(), None)
                .get(old_kit.id.as_str())
                .is_some(),
            "{label}: (a) old kit stays"
        );

        flow.remove_key(
            &grant,
            old_kit.id.as_str(),
            &role,
            &[Staying {
                id: twin.clone(),
                access: StayingAccess::Secret(&daily),
            }],
            &[],
        )
        .unwrap_or_else(|e| {
            panic!(
                "{label}: (b) removal with the twin: {}",
                common::flow_error_kind(&e)
            )
        });
        let after = r.list(r.password.as_bytes(), Some(twin.as_str()));
        assert!(
            after.get(old_kit.id.as_str()).is_none(),
            "{label}: (b) old kit gone"
        );
        assert_eq!(
            after.current().id,
            twin,
            "{label}: (b) twin stays and opens"
        );
    }
}

/// AC-M6-02-10: with real restic, a password another key already has is refused before
/// `key add` (keys sharing a password would make `current` ambiguous across versions).
#[test]
fn ac_m6_02_10_shared_password_is_refused() {
    for (label, restic) in common::restic_binaries_latest() {
        let r = repo(&restic);
        let result = r.flow().add_key(
            &SecretText::from_string(r.password.clone()),
            FlowKind::CreateRecoveryKit,
            1,
        );
        assert_eq!(result.err(), Some(KeyFlowError::PasswordInUse), "{label}");
        assert_eq!(
            r.list(r.password.as_bytes(), None).entries().len(),
            1,
            "{label}: no key added"
        );
    }
}

// ---------------------------------------------------------------------------
// M6-S04: Metadata snapshots
// ---------------------------------------------------------------------------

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

// ---------------------------------------------------------------------------
// M6-S38: Stored password with edge spaces
// ---------------------------------------------------------------------------

/// AC-M6-38-4: a destination whose stored password has a space at both edges (a) still runs its
/// backup through `kestic secret get`: nothing checks
/// or changes a stored password, and restic trims what the password command prints.
#[test]
fn ac_m6_38_4_stored_edge_space_still_backs_up() {
    for (label, restic_bin) in common::restic_binaries_latest() {
        let dir = TempDir::new().expect("tempdir");
        let src = dir.path().join("src");
        fs::create_dir_all(&src).expect("mkdir src");
        fs::write(src.join("file.txt"), b"kestic").expect("write source");
        let rig =
            common::ResticRig::new(dir.path(), &restic_bin, datetime!(2026-12-01 11:00:00 UTC));
        let (dest, password) = rig.local_repo("Local", &dir.path().join("repo"));
        let padded = SecretValue::from_str_secret(format!(" {password} "));
        rig.store
            .set_secret(&dest.id, &SecretKind::Repo, &padded)
            .expect("store the padded password");
        let backup = Backup::new("Docs", Source::folder(&src), dest.id.clone()).expect("backup");

        let result = execute_backup(
            &backup,
            &dest,
            &dir.path().join("state"),
            &rig.runtime(),
            None,
            &[],
            |_| {},
        )
        .unwrap_or_else(|e| panic!("{label}: backup failed: {e}"));
        assert_eq!(
            result.presentation.status,
            RunStatus::Ok,
            "{label}: AC-M6-38-4 (a): the backup runs"
        );
        assert!(
            rig.store
                .get_secret(&dest.id, &SecretKind::Repo)
                .expect("read store")
                .map(|v| v.as_bytes().to_vec())
                == Some(padded.as_bytes().to_vec()),
            "{label}: AC-M6-38-4 (a): the stored password is unchanged"
        );
    }
}

// ---------------------------------------------------------------------------
// M9-#478: Recovery kit verification against real restic
// ---------------------------------------------------------------------------

fn make_runtime(root: &Path) -> PathBuf {
    let runtime = root.join("run");
    fs::create_dir_all(&runtime).expect("runtime");
    fs::set_permissions(&runtime, fs::Permissions::from_mode(0o700)).expect("chmod 0700");
    runtime
}

fn deps<'a>(
    resolved: &'a ResolvedRestic,
    helper: &'a Path,
    runtime_dir: &'a KeyRuntimeDir,
) -> TestRecoveryKitDeps<'a> {
    TestRecoveryKitDeps {
        resolved,
        kestic_binary: helper,
        runtime_dir,
        ssh_config: None,
        limit: Duration::from_secs(30),
        kill_grace: Duration::from_secs(5),
    }
}

fn setup_repo_with_kit(
    restic: &Path,
) -> (
    tempfile::TempDir,
    ResticRig,
    Destination,
    KeyRuntimeDir,
    String,
    String,
    String,
) {
    let dir = short_tempdir("kestic-testkit-478");
    let rig = ResticRig::new(
        dir.path(),
        restic,
        time::macros::datetime!(2026-12-10 12:00 UTC),
    );
    let repo_dir = dir.path().join("repo");
    let daily_pw = strong_password();
    let kit_pw = strong_password();
    let repo = copy_template_repo_with_passwords(restic, &repo_dir, &daily_pw, Some(&kit_pw));
    let kit_id = repo.kit_key_id.expect("kit key id");
    let dest = Destination::new(
        "KitRepo",
        kestic_core::model::DestinationKind::Local { path: repo_dir },
    )
    .expect("dest");
    rig.store
        .set_secret(
            &dest.id,
            &kestic_core::secrets::SecretKind::Repo,
            &kestic_core::secrets::SecretValue::from_str_secret(daily_pw.clone()),
        )
        .expect("store daily pw");
    let runtime = make_runtime(dir.path());
    let runtime_dir = KeyRuntimeDir::open(Some(runtime.as_os_str())).expect("open runtime");
    (dir, rig, dest, runtime_dir, daily_pw, kit_pw, kit_id)
}

/// AC-M9-478-1 (a), (b), (f): real restic 0.18.0 + latest test `matched` (empty repo with 0
/// snapshots), `other_key` (everyday password), and `wrong_password` (exit 12), leaving no `pw-*`
/// files behind.
#[test]
fn ac_m9_478_1_real_restic_matched_other_key_and_wrong_password() {
    for (version, restic_bin) in common::restic_versions::all(VersionDependent::KeyList) {
        let (_dir, rig, dest, runtime_dir, daily_pw, kit_pw, kit_id) =
            setup_repo_with_kit(&restic_bin);
        let d = deps(&rig.resolved, &rig.helper, &runtime_dir);

        // Matched (template repo with 0 snapshots).
        let out_ok = run_test_recovery_kit(
            &d,
            &dest,
            &BackendCredentials::none(),
            &kit_id,
            &SecretText::from_string(kit_pw),
        );
        assert_eq!(
            out_ok,
            TestKitOutcome::Matched {
                matched_key_id: kit_id.parse().expect("kit id")
            },
            "restic {version}: kit passphrase must match"
        );

        // Other key (daily backup password opens repo, but key id != kit_id).
        let out_other = run_test_recovery_kit(
            &d,
            &dest,
            &BackendCredentials::none(),
            &kit_id,
            &SecretText::from_string(daily_pw),
        );
        match out_other {
            TestKitOutcome::OtherKey { matched_key_id } => {
                assert_ne!(matched_key_id.as_str(), kit_id);
            }
            other => panic!("expected OtherKey, got {other:?}"),
        }

        // Wrong password (exit 12).
        let out_wrong = run_test_recovery_kit(
            &d,
            &dest,
            &BackendCredentials::none(),
            &kit_id,
            &SecretText::from_string("definitely-wrong-passphrase-478".to_owned()),
        );
        assert_eq!(out_wrong, TestKitOutcome::WrongPassword);

        // No temporary password files left behind.
        let leftovers: Vec<_> = fs::read_dir(runtime_dir.password_dir())
            .expect("read pw dir")
            .flatten()
            .collect();
        assert!(leftovers.is_empty(), "leftover pw files: {leftovers:?}");
    }
}

// ---------------------------------------------------------------------------
// M7-#386: Change everyday password against real restic
// ---------------------------------------------------------------------------

fn restic_with_pw(bin: &Path, repo: &Path, pw: &str, args: &[&str]) -> std::process::Output {
    Command::new(bin)
        .arg("-r")
        .arg(repo)
        .args(args)
        .env("RESTIC_PASSWORD", pw)
        .env("RESTIC_CACHE_DIR", repo.with_file_name("cache"))
        .output()
        .expect("run restic")
}

struct FileBackedStore {
    path: PathBuf,
}

impl SecretStore for FileBackedStore {
    fn set_secret(
        &self,
        _: &DestinationId,
        _: &SecretKind,
        v: &SecretValue,
    ) -> Result<(), SecretError> {
        fs::write(&self.path, v.as_bytes()).map_err(|e| SecretError::Io(e.to_string()))
    }
    fn get_secret(
        &self,
        _: &DestinationId,
        _: &SecretKind,
    ) -> Result<Option<SecretValue>, SecretError> {
        let bytes = fs::read(&self.path).map_err(|e| SecretError::Io(e.to_string()))?;
        Ok(Some(SecretValue::from_bytes(bytes)))
    }
    fn delete_secret(&self, _: &DestinationId, _: &SecretKind) -> Result<(), SecretError> {
        Ok(())
    }
}

/// AC-M7-386-1 against real restic **0.18.0 and latest**: changes everyday password while keeping
/// both the recovery kit key and an unrelated computer's key valid.
#[test]
fn ac_m7_386_1_real_restic_both_versions_keeps_kit_and_other_key() {
    let binaries = common::restic_binaries_all(VersionDependent::KeyList);
    for (label, bin) in &binaries {
        let dir = TempDir::new().expect("tempdir");
        let repo_dir = dir.path().join("repo");
        let old_pw = strong_password();
        let kit_pw = strong_password();
        let other_pw = strong_password();
        let new_pw = strong_password();

        let tpl = copy_template_repo_with_passwords(bin, &repo_dir, &old_pw, Some(&kit_pw));
        let kit_id = tpl.kit_key_id.expect("kit key id");
        add_test_key(&repo_dir, &old_pw, &other_pw, Some("other-laptop"));

        let dest = Destination::new(
            "Local",
            DestinationKind::Local {
                path: repo_dir.clone(),
            },
        )
        .expect("dest");
        let pw_backing = dir.path().join("stored.secret");
        fs::write(&pw_backing, &old_pw).expect("seed backing");
        let helper = dir.path().join("kestic-secret-helper.sh");
        fs::write(
            &helper,
            format!(
                "#!/bin/sh\ncat '{}'\n",
                pw_backing.to_string_lossy().replace('\'', "'\\''")
            ),
        )
        .expect("write helper");
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o700)).expect("chmod");

        let file_store = FileBackedStore { path: pw_backing };
        let runtime_root = dir.path().join("runtime");
        fs::create_dir_all(&runtime_root).expect("runtime");
        fs::set_permissions(&runtime_root, fs::Permissions::from_mode(0o700)).expect("0700");
        let runtime_dir = KeyRuntimeDir::open(Some(runtime_root.as_os_str())).expect("runtime dir");
        let resolved = resolve_and_check(&ResticProvider::Custom { path: bin.clone() })
            .expect("resolve restic");
        let clock = FakeClock::new(datetime!(2026-12-09 07:00 UTC));
        let flow = KeyFlow::new(
            KeyFlowDeps {
                resolved: &resolved,
                kestic_binary: &helper,
                secret_store: &file_store,
                clock: &clock,
                cache_dir: None,
                runtime_dir,
                limits: KeyFlowLimits::default(),
                ssh_config: None,
            },
            &dest,
        )
        .expect("flow");

        let old_entry = flow.stored_keys().expect("keys").current().clone();
        let changed = flow
            .change_daily_password(&SecretText::from_string(new_pw.clone()))
            .expect("change_daily_password");
        assert_ne!(changed.entry.id, old_entry.id, "{label}: (a) new != old");
        flow.remove_old_daily_key_after_change(&changed, &old_entry, &[kit_id.as_str()])
            .expect("(d) remove old key");
        flow.finish().expect("finish");

        assert_eq!(
            restic_with_pw(bin, &repo_dir, &old_pw, &["snapshots", "--json"])
                .status
                .code(),
            Some(12),
            "{label}: (d) old password fails with Exit 12"
        );
        assert_eq!(
            restic_with_pw(bin, &repo_dir, &new_pw, &["snapshots", "--json"])
                .status
                .code(),
            Some(0),
            "{label}: (d) new password opens repo"
        );
        assert_eq!(
            restic_with_pw(bin, &repo_dir, &kit_pw, &["snapshots", "--json"])
                .status
                .code(),
            Some(0),
            "{label}: (e) recovery kit stays valid"
        );
        assert_eq!(
            restic_with_pw(bin, &repo_dir, &other_pw, &["snapshots", "--json"])
                .status
                .code(),
            Some(0),
            "{label}: (f) other computer key stays valid"
        );
    }
}
