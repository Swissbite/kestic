// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M7-#386 (`FR-41a`): `ChangeRepositoryPassword` and `RemoveKey` over D-Bus against real
//! restic **0.18.0 and latest** — happy path (with kit, without kit, externally deleted kit,
//! other computer's key, `OldDailyKeyOffer` clearing, `kestic-meta` update), validation & secret
//! hygiene, `read_only` / `password_via_env`, Secret Service & step failures, `rest-server
//! --append-only` partial success & cleanup, `DestinationClaims` exclusivity, and restart
//! recovery.

use crate::common;

use common::VersionDependent;
use common::isolated_secret_store;
use common::key_flow::logging_restic;
use common::m3::{
    LockableSecretStore, M3Daemon, M3DaemonOpts, add_local_destination, assert_dbus_error_name,
    dbus_error_kind, restic_variants_all, restic_variants_latest, spawn_m3_daemon,
};
use common::run_isolated_test;
use kestic_core::config::save_config;
use kestic_core::keys::files::{FlowKind, FlowRecord, KeyRuntimeDir};
use kestic_core::keys::list::KeyList;
use kestic_core::meta_snapshot::MetaDocument;
use kestic_core::model::{
    ActiveRecoveryKit, Backup, Destination, DestinationId, DestinationKind, PendingKeyRemoval,
    RunKind, RunStatus, Source,
};
use kestic_core::restic::{SECRET_KIND_REPO, quote_shell};
use kestic_core::restore::RestoreTarget;
use kestic_core::secrets::{SecretError, SecretStore, SecretValue};
use kestic_daemon::dbus_api::{BackendSecrets, KesticDbusError, RestoreRequest};
use kestic_daemon::secrets::SecretServiceStore;
use kestic_i18n::codes::{RestoreOverwrite, ServiceErrorCode};
use kestic_test_support::config::load_config;
use kestic_test_support::password::{assert_no_secret, strong_password};
use kestic_test_support::process::KillOnDrop;
use kestic_test_support::tools::{
    free_loopback_port, rest_server_binary, wait_listening, write_executable,
};
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

struct Rig {
    daemon: M3Daemon,
    bin: PathBuf,
    repo: PathBuf,
    work: PathBuf,
    dest: Destination,
    password: String,
}

impl Rig {
    fn start(root: &Path, sub: &str, bus: &str, bin: &Path, enable_meta: bool) -> Self {
        let work = root.join(sub);
        fs::create_dir_all(&work).expect("work dir");
        let wrapper = logging_restic(&work, bin);
        let daemon = spawn_m3_daemon(
            root,
            M3DaemonOpts {
                enable_meta_snapshots: enable_meta,
                enable_scheduler: enable_meta,
                ..M3DaemonOpts::on_request(sub, bus, &wrapper)
            },
        );
        let repo = work.join("repo");
        let (dest, password) = add_local_destination(&daemon.client, bin, &repo, "Repo", |_| {});
        Self {
            daemon,
            bin: bin.to_path_buf(),
            repo,
            work,
            dest,
            password,
        }
    }

    fn id(&self) -> &str {
        self.dest.id.as_str()
    }

    fn restic(&self, password: &str, args: &[&str]) -> Output {
        let file = self.work.join("direct.pw");
        fs::write(&file, password).expect("pw file");
        let out = Command::new(&self.bin)
            .arg("-r")
            .arg(&self.repo)
            .arg("--password-file")
            .arg(&file)
            .args(args)
            .env("RESTIC_CACHE_DIR", self.work.join("cache"))
            .output()
            .expect("run restic");
        fs::remove_file(&file).expect("rm pw file");
        out
    }

    fn opens(&self, password: &str) -> Option<i32> {
        self.restic(password, &["snapshots", "--json", "--no-lock"])
            .status
            .code()
    }

    fn keys(&self, password: &str) -> KeyList {
        let out = self.restic(password, &["key", "list", "--json", "--no-lock"]);
        KeyList::parse(&String::from_utf8_lossy(&out.stdout)).expect("key list parses")
    }

    fn saved(&self) -> Destination {
        load_config(&self.daemon.config_path)
            .expect("config")
            .destination(&self.dest.id)
            .cloned()
            .expect("destination")
    }

    fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.work.join("calls.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn fail(&self, marker: &str) {
        fs::write(self.work.join(marker), b"").expect("marker");
    }

    fn heal(&self, marker: &str) {
        let _ = fs::remove_file(self.work.join(marker));
    }
}

fn key_flow_code(err: &zbus::Error) -> String {
    assert_dbus_error_name(err, "net.daester.Kestic.Error.KeyFlowFailed");
    match err {
        zbus::Error::MethodError(_, Some(message), _) => message.clone(),
        other => panic!("no message: {}", dbus_error_kind(other)),
    }
}

struct LockOnSetStore {
    inner: SecretServiceStore,
    locked_after_set: AtomicBool,
    lock_gets_once_triggered: bool,
}

impl LockOnSetStore {
    fn new(lock_gets_once_triggered: bool) -> Self {
        Self {
            inner: isolated_secret_store(),
            locked_after_set: AtomicBool::new(false),
            lock_gets_once_triggered,
        }
    }
}

impl SecretStore for LockOnSetStore {
    fn set_secret(
        &self,
        dest_id: &str,
        kind: &str,
        value: &SecretValue,
    ) -> Result<(), SecretError> {
        let _ = (dest_id, kind, value);
        self.locked_after_set.store(true, Ordering::SeqCst);
        Err(SecretError::LockedOrPromptRequired(
            "locked during set_secret".into(),
        ))
    }

    fn get_secret(&self, dest_id: &str, kind: &str) -> Result<Option<SecretValue>, SecretError> {
        if self.lock_gets_once_triggered && self.locked_after_set.load(Ordering::SeqCst) {
            return Err(SecretError::LockedOrPromptRequired(
                "locked after set_secret".into(),
            ));
        }
        self.inner.get_secret(dest_id, kind)
    }

    fn delete_secret(&self, dest_id: &str, kind: &str) -> Result<(), SecretError> {
        self.inner.delete_secret(dest_id, kind)
    }
}

fn wait_meta_daily_key(
    bin: &Path,
    work: &Path,
    repo: &Path,
    password: &str,
    backup_id: &str,
    expected_key_id: &str,
) {
    let pw_file = work.join("meta-check.pw");
    fs::write(&pw_file, password).expect("pw");
    wait_until_within(
        Duration::from_secs(20),
        "meta rewritten with expected daily_key_id",
        || {
            let out = Command::new(bin)
                .args([
                    "-r",
                    repo.to_str().unwrap(),
                    "--password-file",
                    pw_file.to_str().unwrap(),
                    "snapshots",
                    "--json",
                    "--no-lock",
                    "--tag",
                    &format!("kestic-meta:{backup_id}"),
                ])
                .env("RESTIC_CACHE_DIR", work.join("cache"))
                .output()
                .expect("snapshots");
            let list: Vec<serde_json::Value> =
                serde_json::from_slice(&out.stdout).unwrap_or_default();
            let Some(snap_id) = list.last().and_then(|s| s["id"].as_str()) else {
                return false;
            };
            let dump = Command::new(bin)
                .args([
                    "-r",
                    repo.to_str().unwrap(),
                    "--password-file",
                    pw_file.to_str().unwrap(),
                    "dump",
                    "--no-lock",
                    snap_id,
                    "/kestic-meta.json",
                ])
                .env("RESTIC_CACHE_DIR", work.join("cache"))
                .output()
                .expect("dump");
            serde_json::from_slice::<MetaDocument>(&dump.stdout)
                .is_ok_and(|doc| doc.keys.daily_key_id.as_deref() == Some(expected_key_id))
        },
    );
    fs::remove_file(&pw_file).expect("rm");
}

fn wait_no_active_runs(daemon: &M3Daemon) {
    wait_until_within(Duration::from_secs(20), "no active runs on daemon", || {
        daemon.client.get_state().is_ok_and(|s| {
            s.recent_runs
                .iter()
                .all(|r| !matches!(r.status(), RunStatus::Pending | RunStatus::Running))
        })
    });
}

fn verify_offer_invalidation_and_retry_gate_meta(root: &Path, variant: &common::m3::ResticVariant) {
    // Set up a source repo with a real Kestic recovery kit + backup + `kestic-meta` so
    // `ConnectDestination` recognizes the recovery passphrase and produces `OldDailyKeyOffer`.
    let src_rig = Rig::start(
        root,
        &variant.sub("offersrc"),
        &variant.bus_name("M7S386OffSrc"),
        &variant.bin,
        true,
    );
    let kit_pw = strong_password();
    src_rig
        .daemon
        .client
        .activate_recovery_kit(src_rig.id(), &kit_pw, true, "")
        .expect("kit");
    let src_dir = src_rig.work.join("src");
    fs::create_dir_all(&src_dir).expect("src");
    fs::write(src_dir.join("a.txt"), "hello").expect("file");
    let src_backup =
        Backup::new("Docs", Source::folder(&src_dir), src_rig.dest.id.clone()).expect("backup");
    let src_b_id = src_rig
        .daemon
        .client
        .add_backup(&src_backup)
        .expect("add backup");
    let old_daily_id = src_rig.keys(&src_rig.password).current().id.clone();
    wait_meta_daily_key(
        &variant.bin,
        &src_rig.work,
        &src_rig.repo,
        &src_rig.password,
        &src_b_id,
        &old_daily_id,
    );
    let repo = src_rig.repo.clone();
    drop(src_rig);

    let sub = variant.sub("offer");
    let work = root.join(&sub);
    fs::create_dir_all(&work).expect("work");
    let fail_meta = work.join("fail-meta");
    let wrapper = work.join("meta-wrapper");
    write_executable(
        &wrapper,
        &format!(
            "#!/bin/sh\n\
             case \" $* \" in\n\
             \x20 *\" kestic-meta:\"*) [ -f {m} ] && {{ echo 'lock busy' >&2; exit 11; }} ;;\n\
             esac\n\
             exec {bin} \"$@\"\n",
            m = quote_shell(&fail_meta.to_string_lossy()),
            bin = quote_shell(&variant.bin.to_string_lossy()),
        ),
    );
    let daemon = spawn_m3_daemon(
        root,
        M3DaemonOpts {
            enable_meta_snapshots: true,
            enable_scheduler: true,
            ..M3DaemonOpts::on_request(&sub, &variant.bus_name("M7S386Offer"), &wrapper)
        },
    );
    let dest =
        Destination::new("Connected", DestinationKind::Local { path: repo.clone() }).expect("dest");
    let connected = daemon
        .client
        .connect_destination(&dest, &kit_pw, &BackendSecrets::default(), true)
        .expect("connect with recovery passphrase");
    let offer_token = connected.removal_token.expect("offer token");
    let old_daily_key = connected.old_daily_key.expect("old daily key");

    // Provoke a reachable `kestic-meta` write failure (`RetryGate { unreachable: false }`), then
    // rotate password WITHOUT starting a backup afterwards -> scheduler must still rewrite meta.
    fs::write(&fail_meta, b"").expect("fail-meta");
    let src = work.join("src");
    fs::create_dir_all(&src).expect("src");
    fs::write(src.join("a.txt"), "hello").expect("file");
    let backup = Backup::new(
        "Docs2",
        Source::folder(&src),
        DestinationId::parse(&connected.destination_id).expect("id"),
    )
    .expect("backup");
    let backup_id = daemon.client.add_backup(&backup).expect("add backup");
    wait_until_within(Duration::from_secs(20), "meta retry gate recorded", || {
        daemon.client.get_state().is_ok_and(|state| {
            state
                .recent_runs
                .iter()
                .any(|r| matches!(r.kind(), RunKind::Meta { .. }) && r.status() == RunStatus::Error)
        })
    });
    wait_no_active_runs(&daemon);
    fs::remove_file(&fail_meta).expect("heal fail-meta");

    let rotated_pw = strong_password();
    daemon
        .client
        .change_repository_password(&connected.destination_id, &rotated_pw)
        .expect("rotate after connect");
    let err = daemon
        .client
        .remove_old_daily_key(&connected.destination_id, &old_daily_key.id, &offer_token)
        .expect_err("offer must be invalidated after ChangeRepositoryPassword");
    assert_dbus_error_name(&err, "net.daester.Kestic.Error.NotFound");

    let rotated_file = work.join("rotated.pw");
    fs::write(&rotated_file, &rotated_pw).expect("pw");
    let keys_out = Command::new(&variant.bin)
        .args([
            "-r",
            repo.to_str().unwrap(),
            "--password-file",
            rotated_file.to_str().unwrap(),
            "key",
            "list",
            "--json",
            "--no-lock",
        ])
        .env("RESTIC_CACHE_DIR", work.join("cache"))
        .output()
        .expect("key list");
    fs::remove_file(&rotated_file).expect("rm");
    let rotated_id = KeyList::parse(&String::from_utf8_lossy(&keys_out.stdout))
        .expect("parse")
        .current()
        .id
        .clone();
    wait_meta_daily_key(
        &variant.bin,
        &work,
        &repo,
        &rotated_pw,
        &backup_id,
        &rotated_id,
    );
}

fn verify_no_kit_and_deleted_kit(root: &Path, variant: &common::m3::ResticVariant) {
    let nokit = Rig::start(
        root,
        &variant.sub("nokit"),
        &variant.bus_name("M7S386NoKit"),
        &variant.bin,
        false,
    );
    let nokit_new = strong_password();
    nokit
        .daemon
        .client
        .change_repository_password(nokit.id(), &nokit_new)
        .expect("succeeds without recovery kit");
    assert_eq!(nokit.opens(&nokit_new), Some(0));
    assert_eq!(nokit.opens(&nokit.password), Some(12));

    let delkit_pw = strong_password();
    let delkit_new = strong_password();
    nokit
        .daemon
        .client
        .activate_recovery_kit(nokit.id(), &delkit_pw, true, "")
        .expect("add kit");
    let delkit_id = nokit.saved().recovery_kit_key().expect("kit").to_owned();
    assert!(
        nokit
            .restic(&nokit_new, &["key", "remove", &delkit_id])
            .status
            .success()
    );
    nokit
        .daemon
        .client
        .change_repository_password(nokit.id(), &delkit_new)
        .expect("succeeds when recorded kit was externally deleted");
    assert_eq!(nokit.opens(&delkit_new), Some(0));
}

/// AC-M7-386-1 (a)-(f) against real restic **0.18.0 and latest**: happy path with recovery kit +
/// another computer's key + `kestic-meta` rewrite (`daily_key_id == new_id`), plus no-kit and
/// externally deleted kit destinations.
#[test]
fn ac_m7_386_1_change_password_happy_path_keeps_kit_and_other_key() {
    run_isolated_test(
        "ac_m7_386_1_change_password_happy_path_keeps_kit_and_other_key",
        "KESTIC_M7_386_1_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::KeyList) {
                let label = variant.label;
                let sub = variant.sub("happy");
                let bus = variant.bus_name("M7S386Happy");
                let rig = Rig::start(root, &sub, &bus, &variant.bin, true);
                let kit_pw = strong_password();
                let other_pw = strong_password();
                let new_pw = strong_password();

                rig.daemon
                    .client
                    .activate_recovery_kit(rig.id(), &kit_pw, true, "")
                    .expect("activate kit");
                let kit_id = rig
                    .saved()
                    .recovery_kit_key()
                    .expect("kit recorded")
                    .to_owned();

                let other_file = rig.work.join("other.pw");
                fs::write(&other_file, &other_pw).expect("other pw");
                assert!(
                    rig.restic(
                        &rig.password,
                        &[
                            "key",
                            "add",
                            "--host",
                            "other-pc",
                            "--new-password-file",
                            other_file.to_str().unwrap(),
                        ],
                    )
                    .status
                    .success(),
                    "{label}: add other key"
                );
                fs::remove_file(&other_file).expect("rm other pw");
                let other_id = rig.keys(&other_pw).current().id.clone();
                let old_id = rig.keys(&rig.password).current().id.clone();

                let src = rig.work.join("src");
                fs::create_dir_all(&src).expect("src");
                fs::write(src.join("a.txt"), "hello").expect("file");
                let backup =
                    Backup::new("Docs", Source::folder(&src), rig.dest.id.clone()).expect("backup");
                let backup_id = rig.daemon.client.add_backup(&backup).expect("add backup");
                let run_id = rig
                    .daemon
                    .client
                    .start_backup(&backup_id)
                    .expect("start backup");
                wait_until_within(Duration::from_secs(30), "initial backup done", || {
                    rig.daemon
                        .client
                        .get_run_detail(&run_id)
                        .is_ok_and(|r| r.run.status() == RunStatus::Ok)
                });

                rig.daemon
                    .client
                    .change_repository_password(rig.id(), &new_pw)
                    .expect("(a)-(d) ChangeRepositoryPassword");

                let new_id = rig.keys(&new_pw).current().id.clone();
                assert_ne!(new_id, old_id, "{label}: (a) new_id != old_id");
                assert_eq!(
                    rig.opens(&rig.password),
                    Some(12),
                    "{label}: (d) old password rejected (Exit 12)"
                );
                assert_eq!(
                    rig.opens(&new_pw),
                    Some(0),
                    "{label}: (d) new password opens repo"
                );
                assert_eq!(
                    rig.opens(&kit_pw),
                    Some(0),
                    "{label}: (e) recovery kit stays valid"
                );
                assert_eq!(
                    rig.opens(&other_pw),
                    Some(0),
                    "{label}: (f) other computer key stays valid"
                );
                let final_keys = rig.keys(&new_pw);
                assert!(
                    final_keys.get(&old_id).is_none(),
                    "{label}: (d) old removed"
                );
                assert!(final_keys.get(&kit_id).is_some(), "{label}: (e) kit listed");
                assert!(
                    final_keys.get(&other_id).is_some(),
                    "{label}: (f) other listed"
                );
                assert_eq!(
                    rig.saved().daily_key_pending_removal,
                    None,
                    "{label}: (d) no pending removal"
                );

                // Next backup with new stored password succeeds and rewrites `kestic-meta` with
                // `keys.daily_key_id == new_id`.
                let run2 = rig
                    .daemon
                    .client
                    .start_backup(&backup_id)
                    .expect("second backup with new stored password");
                wait_until_within(Duration::from_secs(30), "second backup ok", || {
                    rig.daemon
                        .client
                        .get_run_detail(&run2)
                        .is_ok_and(|r| r.run.status() == RunStatus::Ok)
                });
                wait_until_within(Duration::from_secs(20), "meta rewritten", || {
                    let out = rig.restic(
                        &new_pw,
                        &[
                            "snapshots",
                            "--json",
                            "--tag",
                            &format!("kestic-meta:{backup_id}"),
                        ],
                    );
                    let list: Vec<serde_json::Value> =
                        serde_json::from_slice(&out.stdout).unwrap_or_default();
                    let Some(snap_id) = list.last().and_then(|s| s["id"].as_str()) else {
                        return false;
                    };
                    let dump = rig.restic(
                        &new_pw,
                        &["dump", "--no-lock", snap_id, "/kestic-meta.json"],
                    );
                    serde_json::from_slice::<MetaDocument>(&dump.stdout)
                        .is_ok_and(|doc| doc.keys.daily_key_id.as_deref() == Some(new_id.as_str()))
                });

                // Also works with no recovery kit & externally deleted recovery kit, invalidates
                // `OldDailyKeyOffer`, and clears prior `meta.retry_gates` without needing a backup.
                verify_no_kit_and_deleted_kit(root, &variant);
                verify_offer_invalidation_and_retry_gate_meta(root, &variant);

                let calls = rig.calls().join("\n");
                let cfg_text = fs::read_to_string(&rig.daemon.config_path).expect("config");
                for secret in [&rig.password, &new_pw, &kit_pw, &other_pw] {
                    assert_no_secret(&calls, secret, "calls.log");
                    assert_no_secret(&cfg_text, secret, "config.toml");
                }
            }
        },
    );
}

/// AC-M7-386-2 (a)-(d): invalid passwords (`""`, `> 1024 B`, edge whitespace, BOM, control chars)
/// rejected with `InvalidPassword` before restic; password already in use -> `password_in_use`;
/// current key == `recovery_kit_key_id` -> `removal_refused`; unusable `$XDG_RUNTIME_DIR/kestic`
/// -> `runtime_dir_unusable` (fail closed); `assert_no_secret` on D-Bus errors.
#[test]
fn ac_m7_386_2_validation_password_in_use_and_no_secret_leak() {
    run_isolated_test(
        "ac_m7_386_2_validation_password_in_use_and_no_secret_leak",
        "KESTIC_M7_386_2_INNER",
        |root| {
            let variant = restic_variants_latest().into_iter().next().expect("restic");
            let rig = Rig::start(
                root,
                "val",
                "net.daester.KesticM7S386Val",
                &variant.bin,
                false,
            );
            let calls_before = rig.calls().len();

            let sample = strong_password();
            let leading = format!(" {sample}");
            let trailing = format!("{sample} ");
            let bom = format!("\u{feff}{sample}");
            let newline = format!("{sample}\nmore");
            let tab = format!("{sample}\tmore");
            let long_pw = format!("{sample}{}", "a".repeat(1025));
            for bad in [
                "",
                leading.as_str(),
                trailing.as_str(),
                bom.as_str(),
                newline.as_str(),
                tab.as_str(),
                long_pw.as_str(),
            ] {
                let err = rig
                    .daemon
                    .client
                    .change_repository_password(rig.id(), bad)
                    .expect_err("invalid password must fail");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidPassword");
                if !bad.is_empty() {
                    assert_no_secret(&format!("{err:?}"), &sample, "dbus error");
                }
            }
            assert_eq!(
                rig.calls().len(),
                calls_before,
                "(a) invalid passwords never invoke restic"
            );

            let kit_pw = strong_password();
            rig.daemon
                .client
                .activate_recovery_kit(rig.id(), &kit_pw, true, "")
                .expect("kit");
            let adds_before = rig.calls().iter().filter(|c| c.contains("key add")).count();
            for existing in [&rig.password, &kit_pw] {
                let err = rig
                    .daemon
                    .client
                    .change_repository_password(rig.id(), existing)
                    .expect_err("existing password must be rejected");
                assert_eq!(
                    key_flow_code(&err),
                    "password_in_use",
                    "(b) password_in_use"
                );
                assert_no_secret(&format!("{err:?}"), existing, "dbus error");
            }
            let adds_after = rig.calls().iter().filter(|c| c.contains("key add")).count();
            assert_eq!(
                adds_after, adds_before,
                "(b) no key add for password_in_use"
            );

            // (c) Current key == `recovery_kit_key_id` -> `removal_refused` before `key add`.
            let mut cfg = load_config(&rig.daemon.config_path).expect("cfg");
            let current_id = rig.keys(&rig.password).current().id.clone();
            let dest_mut = cfg
                .destinations
                .iter_mut()
                .find(|d| d.id == rig.dest.id)
                .unwrap();
            let orig_kit = dest_mut.recovery_kit.clone();
            dest_mut.set_active_recovery_kit(
                ActiveRecoveryKit {
                    key_id: current_id,
                    created: None,
                    user_host: None,
                },
                None,
            );
            save_config(&rig.daemon.config_path, &cfg).expect("save cfg");
            let adds_before_refused = rig.calls().iter().filter(|c| c.contains("key add")).count();
            let rig_kit_eq = spawn_m3_daemon(
                root,
                M3DaemonOpts::on_request(
                    "val",
                    "net.daester.KesticM7S386Val2",
                    &rig.work.join("logging-restic"),
                ),
            );
            let err = rig_kit_eq
                .client
                .change_repository_password(rig.id(), &strong_password())
                .expect_err("must refuse when current key is recovery kit");
            assert_eq!(
                key_flow_code(&err),
                "removal_refused",
                "(c) current == recovery_kit_key_id refused"
            );
            assert_eq!(
                rig.calls().iter().filter(|c| c.contains("key add")).count(),
                adds_before_refused,
                "(c) removal_refused runs no key add"
            );
            drop(rig_kit_eq);

            // Restore kit id; verify `stored_password_wrong` before `key add`.
            let mut cfg = load_config(&rig.daemon.config_path).expect("cfg");
            cfg.destinations
                .iter_mut()
                .find(|d| d.id == rig.dest.id)
                .unwrap()
                .recovery_kit = orig_kit;
            save_config(&rig.daemon.config_path, &cfg).expect("save cfg");

            verify_runtime_dir_and_stored_wrong(&rig);
            verify_cmdline_flow_and_history_no_secret(root, &variant);
        },
    );
}

fn verify_runtime_dir_and_stored_wrong(rig: &Rig) {
    let store = isolated_secret_store();
    let wrong_stored = strong_password();
    store
        .set_secret(
            rig.id(),
            SECRET_KIND_REPO,
            &SecretValue::from_str_secret(&wrong_stored),
        )
        .expect("corrupt stored password");
    let adds_before_wrong = rig.calls().iter().filter(|c| c.contains("key add")).count();
    let err = rig
        .daemon
        .client
        .change_repository_password(rig.id(), &strong_password())
        .expect_err("wrong stored password must fail");
    assert_eq!(
        key_flow_code(&err),
        "stored_password_wrong",
        "(c) wrong stored password -> stored_password_wrong"
    );
    assert_eq!(
        rig.calls().iter().filter(|c| c.contains("key add")).count(),
        adds_before_wrong,
        "(c) stored_password_wrong runs no key add"
    );
    store
        .set_secret(
            rig.id(),
            SECRET_KIND_REPO,
            &SecretValue::from_str_secret(&rig.password),
        )
        .expect("restore stored password");

    let rt_base = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").expect("rt"));
    fs::set_permissions(&rt_base, fs::Permissions::from_mode(0o777)).expect("bad mode");
    let err = rig
        .daemon
        .client
        .change_repository_password(rig.id(), &strong_password())
        .expect_err("world-accessible XDG_RUNTIME_DIR must fail closed");
    fs::set_permissions(&rt_base, fs::Permissions::from_mode(0o700)).expect("restore");
    assert_eq!(
        key_flow_code(&err),
        "runtime_dir_unusable",
        "(d) unsafe XDG_RUNTIME_DIR fails closed"
    );

    let kestic_rt = rt_base.join("kestic");
    let kestic_bak = rt_base.join("kestic-bak");
    if kestic_rt.exists() {
        fs::rename(&kestic_rt, &kestic_bak).expect("rename kestic rt");
    }
    let symlink_target = rt_base.join("kestic-sym-target");
    fs::create_dir_all(&symlink_target).expect("mkdir target");
    symlink(&symlink_target, &kestic_rt).expect("symlink kestic");
    let err = rig
        .daemon
        .client
        .change_repository_password(rig.id(), &strong_password())
        .expect_err("symlinked runtime dir must fail closed");
    fs::remove_file(&kestic_rt).expect("rm symlink");
    if kestic_bak.exists() {
        fs::rename(&kestic_bak, &kestic_rt).expect("restore kestic rt");
    }
    assert_eq!(
        key_flow_code(&err),
        "runtime_dir_unusable",
        "(d) symlinked XDG_RUNTIME_DIR/kestic fails closed"
    );
}

fn verify_cmdline_flow_and_history_no_secret(root: &Path, variant: &common::m3::ResticVariant) {
    let work = root.join("hygiene");
    fs::create_dir_all(&work).expect("work");
    let cmdlines = work.join("cmdlines.log");
    let flow_snap = work.join("flow-snap.log");
    let wrapper = work.join("hygiene-restic");
    write_executable(
        &wrapper,
        &format!(
            "#!/bin/sh\n\
             tr '\\0' ' ' < /proc/$$/cmdline >> {cmd}\n\
             printf '\\n' >> {cmd}\n\
             if [ -d \"$XDG_RUNTIME_DIR/kestic/key-flows\" ]; then\n\
             \x20 cat \"$XDG_RUNTIME_DIR\"/kestic/key-flows/key-flow-*.json >> {fl} 2>/dev/null || true\n\
             \x20 printf '\\n' >> {fl}\n\
             fi\n\
             exec {bin} \"$@\"\n",
            cmd = quote_shell(&cmdlines.to_string_lossy()),
            fl = quote_shell(&flow_snap.to_string_lossy()),
            bin = quote_shell(&variant.bin.to_string_lossy()),
        ),
    );
    let daemon = spawn_m3_daemon(
        root,
        M3DaemonOpts::on_request("hygiene", "net.daester.KesticM7S386Hyg", &wrapper),
    );
    let repo = work.join("repo");
    let (dest, old_pw) = add_local_destination(&daemon.client, &variant.bin, &repo, "Hyg", |_| {});
    let new_pw = strong_password();
    daemon
        .client
        .change_repository_password(dest.id.as_str(), &new_pw)
        .expect("change succeeds");
    let cmd_text = fs::read_to_string(&cmdlines).expect("cmdlines");
    let flow_text = fs::read_to_string(&flow_snap).expect("flow-snap");
    assert!(!cmd_text.is_empty(), "(d) cmdlines captured");
    assert!(!flow_text.trim().is_empty(), "(d) mid-flow json captured");
    let history_bytes = fs::read(daemon.state_dir.join("history.db")).unwrap_or_default();
    let history_text = String::from_utf8_lossy(&history_bytes);
    for secret in [&old_pw, &new_pw] {
        assert_no_secret(&cmd_text, secret, "/proc/<pid>/cmdline");
        assert_no_secret(&flow_text, secret, "mid-flow key-flow-*.json");
        assert_no_secret(&history_text, secret, "history.db");
    }
}

/// AC-M7-386-3 (a)-(c) against real restic **0.18.0 and latest**: refuses `read_only = true`
/// (`ReadOnlyDestination`, also when combined with `password_via_env = true`) and
/// `password_via_env = true` (`KeyFlowFailed(password_via_env)`); toggling `password_via_env`
/// back via `UpdateDestinationPassword` re-enables `ChangeRepositoryPassword`.
#[test]
fn ac_m7_386_3_refuses_read_only_and_password_via_env() {
    run_isolated_test(
        "ac_m7_386_3_refuses_read_only_and_password_via_env",
        "KESTIC_M7_386_3_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::KeyList) {
                let label = variant.label;
                let sub = variant.sub("ro-env");
                let bus = variant.bus_name("M7S386RoEnv");
                let rig = Rig::start(root, &sub, &bus, &variant.bin, false);

                // Initialize a repo directly with `RESTIC_PASSWORD` having edge whitespace so
                // `AddDestination("connect")` sets `password_via_env = true` (AC-M6-06-11), then
                // also add a normal key so we can toggle `password_via_env` back off cleanly.
                let edge_repo = rig.work.join("edge-repo");
                fs::create_dir_all(&edge_repo).expect("edge-repo");
                let edge_pw = format!(" {} ", strong_password());
                let normal_pw = strong_password();
                assert!(
                    Command::new(&variant.bin)
                        .args(["-r", edge_repo.to_str().unwrap(), "init"])
                        .env("RESTIC_PASSWORD", &edge_pw)
                        .env("RESTIC_CACHE_DIR", rig.work.join("cache"))
                        .status()
                        .expect("init edge repo")
                        .success(),
                    "{label}: init edge-whitespace repo"
                );
                let normal_file = rig.work.join("normal.pw");
                fs::write(&normal_file, &normal_pw).expect("normal pw");
                assert!(
                    Command::new(&variant.bin)
                        .args([
                            "-r",
                            edge_repo.to_str().unwrap(),
                            "key",
                            "add",
                            "--new-password-file",
                            normal_file.to_str().unwrap(),
                        ])
                        .env("RESTIC_PASSWORD", &edge_pw)
                        .env("RESTIC_CACHE_DIR", rig.work.join("cache"))
                        .status()
                        .expect("add normal key")
                        .success(),
                    "{label}: add normal key to edge repo"
                );
                fs::remove_file(&normal_file).expect("rm normal pw");
                let edge_dest = Destination::new(
                    "EdgeDest",
                    DestinationKind::Local {
                        path: edge_repo.clone(),
                    },
                )
                .expect("edge dest");
                let edge_id = rig
                    .daemon
                    .client
                    .add_destination(&edge_dest, "connect", &edge_pw, &BackendSecrets::default())
                    .expect("connect edge repo");
                let edge_saved = load_config(&rig.daemon.config_path)
                    .expect("cfg")
                    .destinations
                    .into_iter()
                    .find(|d| d.id.as_str() == edge_id)
                    .expect("edge dest saved");
                assert!(
                    edge_saved.password_via_env,
                    "{label}: password_via_env=true"
                );

                let store = isolated_secret_store();
                let edge_keys_before =
                    sorted_key_ids_env(&variant.bin, &edge_repo, &rig.work.join("cache"), &edge_pw);
                let edge_secret_before = store
                    .get_secret(&edge_id, SECRET_KIND_REPO)
                    .expect("get")
                    .expect("stored")
                    .as_bytes()
                    .to_vec();
                let calls_before = rig.calls().len();
                let err = rig
                    .daemon
                    .client
                    .change_repository_password(&edge_id, &strong_password())
                    .expect_err("password_via_env must refuse");
                assert_eq!(
                    key_flow_code(&err),
                    "password_via_env",
                    "{label}: (b) password_via_env refused"
                );
                assert_eq!(
                    rig.calls().len(),
                    calls_before,
                    "{label}: (b) refused before restic"
                );
                let edge_keys_after =
                    sorted_key_ids_env(&variant.bin, &edge_repo, &rig.work.join("cache"), &edge_pw);
                assert_eq!(
                    edge_keys_after, edge_keys_before,
                    "{label}: (c) edge keys unchanged"
                );
                assert_eq!(
                    store
                        .get_secret(&edge_id, SECRET_KIND_REPO)
                        .expect("get")
                        .expect("stored")
                        .as_bytes(),
                    edge_secret_before.as_slice(),
                    "{label}: (c) edge SecretStore unchanged"
                );

                // Toggle back to normal password -> succeeds.
                rig.daemon
                    .client
                    .update_destination_password(&edge_id, &normal_pw)
                    .expect("switch to normal password");
                let edge_saved = load_config(&rig.daemon.config_path)
                    .expect("cfg")
                    .destinations
                    .into_iter()
                    .find(|d| d.id.as_str() == edge_id)
                    .expect("edge dest saved");
                assert!(
                    !edge_saved.password_via_env,
                    "{label}: password_via_env=false"
                );
                let changed_pw = strong_password();
                rig.daemon
                    .client
                    .change_repository_password(&edge_id, &changed_pw)
                    .expect("succeeds after clearing password_via_env");
                assert!(
                    Command::new(&variant.bin)
                        .args(["-r", edge_repo.to_str().unwrap(), "snapshots", "--json"])
                        .env("RESTIC_PASSWORD", &changed_pw)
                        .env("RESTIC_CACHE_DIR", rig.work.join("cache"))
                        .status()
                        .expect("snapshots")
                        .success(),
                    "{label}: new password opens edge repo"
                );

                verify_read_only_refusals(root, &variant, &sub, &rig);
            }
        },
    );
}

fn sorted_key_ids_env(bin: &Path, repo: &Path, cache: &Path, pw: &str) -> Vec<String> {
    let out = Command::new(bin)
        .args([
            "-r",
            repo.to_str().unwrap(),
            "key",
            "list",
            "--json",
            "--no-lock",
        ])
        .env("RESTIC_PASSWORD", pw)
        .env("RESTIC_CACHE_DIR", cache)
        .output()
        .expect("key list");
    let mut ids: Vec<String> = KeyList::parse(&String::from_utf8_lossy(&out.stdout))
        .expect("parse")
        .entries()
        .iter()
        .map(|e| e.id.clone())
        .collect();
    ids.sort();
    ids
}

fn verify_read_only_refusals(
    root: &Path,
    variant: &common::m3::ResticVariant,
    sub: &str,
    rig: &Rig,
) {
    let label = variant.label;
    let store = isolated_secret_store();
    let mut ro_keys_before: Vec<String> = rig
        .keys(&rig.password)
        .entries()
        .iter()
        .map(|e| e.id.clone())
        .collect();
    ro_keys_before.sort();
    let ro_secret_before = store
        .get_secret(rig.id(), SECRET_KIND_REPO)
        .expect("get")
        .expect("stored")
        .as_bytes()
        .to_vec();
    for (ro_case, also_env) in [("read_only_only", false), ("read_only_and_env", true)] {
        let mut cfg = load_config(&rig.daemon.config_path).expect("cfg");
        let target = cfg
            .destinations
            .iter_mut()
            .find(|d| d.id == rig.dest.id)
            .unwrap();
        target.read_only = true;
        target.password_via_env = also_env;
        save_config(&rig.daemon.config_path, &cfg).expect("save ro");
        let ro_daemon = spawn_m3_daemon(
            root,
            M3DaemonOpts::on_request(
                sub,
                &variant.bus_name(if also_env {
                    "M7S386RoEnv2"
                } else {
                    "M7S386Ro1"
                }),
                &rig.work.join("logging-restic"),
            ),
        );
        let calls_before_ro = rig.calls().len();
        let err = ro_daemon
            .client
            .change_repository_password(rig.id(), &strong_password())
            .expect_err("read_only must refuse");
        assert_dbus_error_name(&err, "net.daester.Kestic.Error.ReadOnlyDestination");
        assert_eq!(
            rig.calls().len(),
            calls_before_ro,
            "{label}/{ro_case}: (a) refused before restic"
        );
        let mut ro_keys_after: Vec<String> = rig
            .keys(&rig.password)
            .entries()
            .iter()
            .map(|e| e.id.clone())
            .collect();
        ro_keys_after.sort();
        assert_eq!(
            ro_keys_after, ro_keys_before,
            "{label}/{ro_case}: (c) keys unchanged"
        );
        assert_eq!(
            store
                .get_secret(rig.id(), SECRET_KIND_REPO)
                .expect("get")
                .expect("stored")
                .as_bytes(),
            ro_secret_before.as_slice(),
            "{label}/{ro_case}: (c) SecretStore unchanged"
        );
    }
}

/// AC-M7-386-4 (a)-(c) over D-Bus against real restic **0.18.0 and latest**: failures at
/// `key add`, `prove`, and locked Secret Service never remove the old key and keep old access.
#[test]
fn ac_m7_386_4_dbus_failures_keep_old_key_and_secret_intact() {
    run_isolated_test(
        "ac_m7_386_4_dbus_failures_keep_old_key_and_secret_intact",
        "KESTIC_M7_386_4_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::KeyList) {
                let label = variant.label;
                let sub = variant.sub("fail");
                let bus = variant.bus_name("M7S386Fail");
                let rig = Rig::start(root, &sub, &bus, &variant.bin, false);
                let old_id = rig.keys(&rig.password).current().id.clone();

                rig.fail("fail-add");
                let err = rig
                    .daemon
                    .client
                    .change_repository_password(rig.id(), &strong_password())
                    .expect_err("add fails");
                assert_eq!(key_flow_code(&err), "not_added", "{label}: (a) not_added");
                assert_eq!(rig.opens(&rig.password), Some(0), "{label}: (a) old valid");
                rig.heal("fail-add");

                rig.fail("fail-proof");
                let err = rig
                    .daemon
                    .client
                    .change_repository_password(rig.id(), &strong_password())
                    .expect_err("prove fails");
                assert_eq!(
                    key_flow_code(&err),
                    "unverifiable",
                    "{label}: (b) proof failure"
                );
                assert_eq!(rig.opens(&rig.password), Some(0), "{label}: (b) old valid");
                assert!(
                    rig.keys(&rig.password).get(&old_id).is_some(),
                    "{label}: (b) old key present"
                );
                assert_eq!(
                    rig.keys(&rig.password).entries().len(),
                    1,
                    "{label}: (b) added key withdrawn after proof failure"
                );

                // (b2) Proof failure + withdrawal failure -> unwithdrawn key recorded in
                // `daily_key_pending_removal`, old password remains active.
                rig.fail("fail-remove");
                let err = rig
                    .daemon
                    .client
                    .change_repository_password(rig.id(), &strong_password())
                    .expect_err("prove + withdraw fail");
                assert_eq!(
                    key_flow_code(&err),
                    "unverifiable",
                    "{label}: (b2) proof failure"
                );
                let unwithdrawn = rig
                    .saved()
                    .daily_key_pending_removal
                    .expect("(b2) unwithdrawn key recorded in daily_key_pending_removal");
                assert_ne!(unwithdrawn.key_id, old_id, "(b2) recorded key is new key");
                assert_eq!(rig.opens(&rig.password), Some(0), "{label}: (b2) old valid");
                rig.heal("fail-proof");
                rig.heal("fail-remove");
                rig.daemon
                    .client
                    .remove_key(rig.id(), &unwithdrawn.key_id)
                    .expect("(b2) clean up unwithdrawn key");
                assert_eq!(rig.keys(&rig.password).entries().len(), 1);

                // (c1) SecretStore locked before `key add`.
                let store: Arc<dyn SecretStore + Send + Sync> =
                    Arc::new(LockableSecretStore::new(true));
                let locked_daemon = spawn_m3_daemon(
                    root,
                    M3DaemonOpts {
                        secret_store: Some(store),
                        ..M3DaemonOpts::on_request(
                            &sub,
                            &variant.bus_name("M7S386Locked"),
                            &variant.bin,
                        )
                    },
                );
                let err = locked_daemon
                    .client
                    .change_repository_password(rig.id(), &strong_password())
                    .expect_err("locked secret store must fail");
                assert_eq!(
                    KesticDbusError::from(err).code(),
                    ServiceErrorCode::SecretStoreLocked,
                    "{label}: (c1) SecretStoreLocked"
                );
                assert_eq!(rig.opens(&rig.password), Some(0), "{label}: (c1) old valid");
                drop(locked_daemon);

                verify_mid_flow_lock_and_post_store_refusal(root, &variant, &rig, &sub, &old_id);
            }
        },
    );
}

fn verify_mid_flow_lock_and_post_store_refusal(
    root: &Path,
    variant: &common::m3::ResticVariant,
    rig: &Rig,
    sub: &str,
    old_id: &str,
) {
    let label = variant.label;
    // (c2) SecretStore locks during `set_secret` while `get_secret` works -> `new_id` withdrawn.
    let lock_set_only: Arc<dyn SecretStore + Send + Sync> = Arc::new(LockOnSetStore::new(false));
    let d_withdraw = spawn_m3_daemon(
        root,
        M3DaemonOpts {
            secret_store: Some(lock_set_only),
            ..M3DaemonOpts::on_request(
                sub,
                &variant.bus_name("M7S386LockSet1"),
                &rig.work.join("logging-restic"),
            )
        },
    );
    let err = d_withdraw
        .client
        .change_repository_password(rig.id(), &strong_password())
        .expect_err("set_secret lock must fail");
    assert_eq!(
        KesticDbusError::from(err).code(),
        ServiceErrorCode::SecretStoreLocked,
        "{label}: (c2) SecretStoreLocked during set_secret"
    );
    assert_eq!(
        rig.keys(&rig.password).entries().len(),
        1,
        "{label}: (c2) new key withdrawn when store locks on set_secret"
    );
    drop(d_withdraw);

    // (c3) SecretStore locks during `set_secret` AND withdrawal also fails (`fail-remove`) ->
    // `new_id` is persisted in `daily_key_pending_removal`, old key stays active.
    rig.fail("fail-remove");
    let lock_both: Arc<dyn SecretStore + Send + Sync> = Arc::new(LockOnSetStore::new(true));
    let d_record = spawn_m3_daemon(
        root,
        M3DaemonOpts {
            secret_store: Some(lock_both),
            ..M3DaemonOpts::on_request(
                sub,
                &variant.bus_name("M7S386LockSet2"),
                &rig.work.join("logging-restic"),
            )
        },
    );
    let err = d_record
        .client
        .change_repository_password(rig.id(), &strong_password())
        .expect_err("set_secret + withdraw failure must fail");
    assert_eq!(
        KesticDbusError::from(err).code(),
        ServiceErrorCode::SecretStoreLocked,
        "{label}: (c3) SecretStoreLocked"
    );
    rig.heal("fail-remove");
    let recorded = rig
        .saved()
        .daily_key_pending_removal
        .expect("(c3) unwithdrawn new key recorded in daily_key_pending_removal");
    assert_ne!(recorded.key_id, old_id);
    assert_eq!(rig.opens(&rig.password), Some(0), "{label}: (c3) old valid");
    drop(d_record);

    // Unlock (original daemon uses normal store) -> remove recorded unwithdrawn key cleanly.
    let d_clean = spawn_m3_daemon(
        root,
        M3DaemonOpts::on_request(
            sub,
            &variant.bus_name("M7S386LockClean"),
            &rig.work.join("logging-restic"),
        ),
    );
    d_clean
        .client
        .remove_key(rig.id(), &recorded.key_id)
        .expect("(c3) remove recorded unwithdrawn key");
    assert_eq!(rig.keys(&rig.password).entries().len(), 1);

    // (d) Post-`secure_stored` refusal (`on-remove` removes kit key -> `staying_key_lost`) keeps
    // new password active in SecretStore and retains `daily_key_pending_removal = Some(old_id)`.
    let kit_pw = strong_password();
    d_clean
        .client
        .activate_recovery_kit(rig.id(), &kit_pw, true, "")
        .expect("kit");
    let kit_id = rig.saved().recovery_kit_key().expect("kit id").to_owned();
    let pw_file = rig.work.join("hook-old.pw");
    fs::write(&pw_file, &rig.password).expect("pw");
    let hook = rig.work.join("on-remove");
    fs::write(
        &hook,
        format!(
            "env -u RESTIC_PASSWORD_COMMAND -u RESTIC_PASSWORD {bin} -r {repo} --password-file {pw} key remove {kit}\nrm -f {hook}\n",
            bin = quote_shell(&variant.bin.to_string_lossy()),
            repo = quote_shell(&rig.repo.to_string_lossy()),
            pw = quote_shell(&pw_file.to_string_lossy()),
            kit = quote_shell(&kit_id),
            hook = quote_shell(&hook.to_string_lossy()),
        ),
    )
    .expect("write hook");
    let new_pw = strong_password();
    let err = d_clean
        .client
        .change_repository_password(rig.id(), &new_pw)
        .expect_err("(d) missing staying kit key during remove must fail");
    assert_eq!(
        key_flow_code(&err),
        "staying_key_lost",
        "{label}: (d) staying_key_lost"
    );
    assert_eq!(rig.opens(&new_pw), Some(0), "{label}: (d) new pw active");
    assert_eq!(
        rig.saved()
            .daily_key_pending_removal
            .as_ref()
            .map(|p| p.key_id.as_str()),
        Some(old_id),
        "{label}: (d) daily_key_pending_removal retained"
    );
    let _ = fs::remove_file(&pw_file);
}

/// AC-M7-386-5 (a)-(d) against real restic **0.18.0 and latest** + `rest-server --append-only`:
/// `key remove` HTTP 403 keeps new password active, persists `daily_key_pending_removal` (not
/// `recovery_kit_pending_removal`), rejects repeat `ChangeRepositoryPassword` with
/// `old_daily_key_pending`, prevents deadlock after `UpdateDestinationPassword(old_pw)`, and
/// cleans up cleanly via `RemoveKey`.
fn verify_append_only_rest_change(root: &Path, variant: &common::m3::ResticVariant) {
    let label = variant.label;
    let ao_sub = variant.sub("ao");
    let ao_work = root.join(&ao_sub);
    let ao_data = ao_work.join("rest-data");
    fs::create_dir_all(&ao_data).expect("mkdir rest-data");
    let port = free_loopback_port();
    let addr = format!("127.0.0.1:{port}");
    let mut cmd = Command::new(rest_server_binary());
    cmd.args([
        "--path",
        ao_data.to_str().unwrap(),
        "--listen",
        &addr,
        "--no-auth",
        "--append-only",
    ]);
    let mut server = KillOnDrop::spawn(
        cmd.stdout(Stdio::null()).stderr(Stdio::null()),
        "rest-server-ao",
    );
    let _s = wait_listening(
        Some(&mut server),
        port,
        Duration::from_secs(5),
        "rest-server-ao",
        String::new,
    );
    let daemon = spawn_m3_daemon(
        root,
        M3DaemonOpts::on_request(&ao_sub, &variant.bus_name("M7S386Ao"), &variant.bin),
    );
    let old_pw = strong_password();
    let new_pw = strong_password();
    let rest_url = format!("http://{addr}");
    let dest = Destination::new(
        "AppendOnly",
        DestinationKind::Rest {
            url: rest_url.clone(),
            username: None,
        },
    )
    .expect("rest dest");
    let dest_id = daemon
        .client
        .add_destination(&dest, "init", &old_pw, &BackendSecrets::default())
        .expect("init append-only rest dest");

    let old_keys_out = Command::new(&variant.bin)
        .args(["-r", &format!("rest:{rest_url}"), "key", "list", "--json"])
        .env("RESTIC_PASSWORD", &old_pw)
        .env("RESTIC_CACHE_DIR", ao_work.join("cache"))
        .output()
        .expect("key list");
    let old_id = KeyList::parse(&String::from_utf8_lossy(&old_keys_out.stdout))
        .expect("parse")
        .current()
        .id
        .clone();

    let err = daemon
        .client
        .change_repository_password(&dest_id, &new_pw)
        .expect_err("append-only must fail on key remove");
    assert_eq!(
        key_flow_code(&err),
        "old_daily_key_kept",
        "{label}: (b) append-only reports old_daily_key_kept"
    );
    let saved = load_config(&daemon.config_path)
        .expect("cfg")
        .destinations
        .into_iter()
        .find(|d| d.id.as_str() == dest_id)
        .expect("dest");
    assert_eq!(
        saved
            .daily_key_pending_removal
            .as_ref()
            .map(|p| p.key_id.as_str()),
        Some(old_id.as_str()),
        "{label}: (b) old_id recorded in daily_key_pending_removal"
    );
    assert_eq!(
        saved.pending_kit_removal(),
        None,
        "{label}: (b) recovery_kit_pending_removal untouched"
    );
    assert!(
        Command::new(&variant.bin)
            .args(["-r", &format!("rest:{rest_url}"), "snapshots", "--json"])
            .env("RESTIC_PASSWORD", &new_pw)
            .env("RESTIC_CACHE_DIR", ao_work.join("cache"))
            .status()
            .expect("snapshots")
            .success(),
        "{label}: (a) new password opens append-only repo"
    );
    let err = daemon
        .client
        .change_repository_password(&dest_id, &strong_password())
        .expect_err("repeat change while pending must fail");
    assert_eq!(
        key_flow_code(&err),
        "old_daily_key_pending",
        "{label}: (c) old_daily_key_pending"
    );
    drop(daemon);
    drop(server);
}

fn verify_local_cleanup_and_deadlock_freedom(root: &Path, variant: &common::m3::ResticVariant) {
    let label = variant.label;
    let rig = Rig::start(
        root,
        &variant.sub("cleanup"),
        &variant.bus_name("M7S386Clean"),
        &variant.bin,
        true,
    );
    let kit_pw = strong_password();
    rig.daemon
        .client
        .activate_recovery_kit(rig.id(), &kit_pw, true, "")
        .expect("kit");
    let kit_id = rig.saved().recovery_kit_key().expect("kit id").to_owned();
    let old_id = rig.keys(&rig.password).current().id.clone();

    // Add a backup and wait for initial `kestic-meta` so we can verify `meta_pending` after
    // `old_daily_key_kept`.
    let src = rig.work.join("src");
    fs::create_dir_all(&src).expect("src");
    fs::write(src.join("f.txt"), "data").expect("file");
    let backup = Backup::new("Docs", Source::folder(&src), rig.dest.id.clone()).expect("backup");
    let backup_id = rig.daemon.client.add_backup(&backup).expect("add backup");
    wait_meta_daily_key(
        &variant.bin,
        &rig.work,
        &rig.repo,
        &rig.password,
        &backup_id,
        &old_id,
    );
    wait_no_active_runs(&rig.daemon);

    rig.fail("fail-remove");
    let pw2 = strong_password();
    let err = rig
        .daemon
        .client
        .change_repository_password(rig.id(), &pw2)
        .expect_err("injected remove failure");
    assert_eq!(key_flow_code(&err), "old_daily_key_kept");
    assert_eq!(
        rig.saved()
            .daily_key_pending_removal
            .as_ref()
            .map(|p| p.key_id.as_str()),
        Some(old_id.as_str())
    );
    let new_id = rig.keys(&pw2).current().id.clone();
    // (a) `kestic-meta` was reset on `old_daily_key_kept` and rewrites with `new_id`.
    wait_meta_daily_key(
        &variant.bin,
        &rig.work,
        &rig.repo,
        &pw2,
        &backup_id,
        &new_id,
    );
    wait_no_active_runs(&rig.daemon);
    rig.heal("fail-remove");

    // (d) RemoveKey refuses kit ID and foreign ID with InvalidInput.
    let err = rig
        .daemon
        .client
        .remove_key(rig.id(), &kit_id)
        .expect_err("RemoveKey must refuse kit ID");
    assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidInput");
    let foreign_id = "ab".repeat(32);
    let err = rig
        .daemon
        .client
        .remove_key(rig.id(), &foreign_id)
        .expect_err("RemoveKey must refuse foreign ID");
    assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidInput");

    // (d) RemoveKey works cleanly after a daemon restart; stop `rig.daemon` first so no
    // background meta scheduler races with the restarted daemon on the same config/state dir.
    let sub_clean = variant.sub("cleanup");
    let Rig {
        daemon: old_daemon,
        bin,
        repo,
        work,
        dest,
        password,
    } = rig;
    old_daemon.stop();
    let rig_restart = spawn_m3_daemon(
        root,
        M3DaemonOpts::on_request(
            &sub_clean,
            &variant.bus_name("M7S386CleanR"),
            &work.join("logging-restic"),
        ),
    );
    let rig = Rig {
        daemon: rig_restart,
        bin,
        repo,
        work,
        dest,
        password,
    };
    rig.daemon
        .client
        .remove_key(rig.id(), &old_id)
        .expect("RemoveKey removes pending old daily key after restart");
    assert_eq!(rig.saved().daily_key_pending_removal, None);
    assert_eq!(rig.opens(&rig.password), Some(12), "{label}: (d) old gone");
    assert_eq!(rig.opens(&pw2), Some(0), "{label}: (d) new works");
    assert_eq!(rig.opens(&kit_pw), Some(0), "{label}: (d) kit intact");

    verify_deadlock_freedom_and_external_cleanup(&rig, &pw2, label);
    rig.daemon.stop();
}

fn verify_deadlock_freedom_and_external_cleanup(rig: &Rig, pw2: &str, label: &str) {
    // (c) Deadlock freedom after `UpdateDestinationPassword(pw2)`: RemoveKey refuses `current`
    // and clears stale record; and repeat ChangeRepositoryPassword also auto-clears `current`.
    rig.fail("fail-remove");
    let pw3 = strong_password();
    let pw2_id = rig.keys(pw2).current().id.clone();
    let err = rig
        .daemon
        .client
        .change_repository_password(rig.id(), &pw3)
        .expect_err("second remove fail");
    assert_eq!(key_flow_code(&err), "old_daily_key_kept");
    rig.heal("fail-remove");
    rig.daemon
        .client
        .update_destination_password(rig.id(), pw2)
        .expect("switch back to pw2");
    let err = rig
        .daemon
        .client
        .remove_key(rig.id(), &pw2_id)
        .expect_err("RemoveKey must refuse removing now-current key");
    assert_eq!(key_flow_code(&err), "removal_refused");
    assert_eq!(
        rig.saved().daily_key_pending_removal,
        None,
        "{label}: RemoveKey clears stale current-key pending record"
    );
    assert_eq!(rig.opens(pw2), Some(0), "{label}: pw2 still opens repo");

    // Re-trigger pending + switch back + repeat ChangeRepositoryPassword without RemoveKey.
    rig.fail("fail-remove");
    let pw3b = strong_password();
    let err = rig
        .daemon
        .client
        .change_repository_password(rig.id(), &pw3b)
        .expect_err("remove fail");
    assert_eq!(key_flow_code(&err), "old_daily_key_kept");
    rig.heal("fail-remove");
    rig.daemon
        .client
        .update_destination_password(rig.id(), pw2)
        .expect("switch back to pw2 again");
    let pw4 = strong_password();
    rig.daemon
        .client
        .change_repository_password(rig.id(), &pw4)
        .expect("no deadlock after switching back to pending key");
    assert_eq!(rig.opens(&pw4), Some(0));
    assert_eq!(rig.saved().daily_key_pending_removal, None);

    // (c)/(d) External removal of pending `old_id`: cleared automatically by repeat
    // ChangeRepositoryPassword AND by RemoveKey when already missing.
    rig.fail("fail-remove");
    let pw5 = strong_password();
    let pw4_id = rig.keys(&pw4).current().id.clone();
    let err = rig
        .daemon
        .client
        .change_repository_password(rig.id(), &pw5)
        .expect_err("remove fail for external cleanup");
    assert_eq!(key_flow_code(&err), "old_daily_key_kept");
    rig.heal("fail-remove");
    assert!(
        rig.restic(&pw5, &["key", "remove", &pw4_id])
            .status
            .success()
    );
    let pw6 = strong_password();
    rig.daemon
        .client
        .change_repository_password(rig.id(), &pw6)
        .expect("(c) repeat change auto-clears externally removed pending key");
    assert_eq!(rig.saved().daily_key_pending_removal, None);
    let state_after_change = rig.daemon.client.get_state().expect("state after change");
    assert!(
        !state_after_change
            .destinations
            .iter()
            .find(|d| d.destination.id == rig.dest.id)
            .expect("dest summary")
            .busy,
        "(c) destination summary busy is false once ChangeRepositoryPassword finishes"
    );

    rig.fail("fail-remove");
    let pw7 = strong_password();
    let pw6_id = rig.keys(&pw6).current().id.clone();
    let err = rig
        .daemon
        .client
        .change_repository_password(rig.id(), &pw7)
        .expect_err("remove fail for already-missing RemoveKey");
    assert_eq!(key_flow_code(&err), "old_daily_key_kept");
    rig.heal("fail-remove");
    assert!(
        rig.restic(&pw7, &["key", "remove", &pw6_id])
            .status
            .success()
    );
    rig.daemon
        .client
        .remove_key(rig.id(), &pw6_id)
        .expect("(d) RemoveKey clears already-missing pending key");
    assert_eq!(rig.saved().daily_key_pending_removal, None);
    let state_after_rem = rig.daemon.client.get_state().expect("state after remove");
    assert!(
        !state_after_rem
            .destinations
            .iter()
            .find(|d| d.destination.id == rig.dest.id)
            .expect("dest summary")
            .busy,
        "(d) destination summary busy is false after RemoveKey"
    );

    verify_leftover_after_obsolete_pending(rig, &pw7);
}

fn verify_leftover_after_obsolete_pending(rig: &Rig, current_pw: &str) {
    // Double-fault recovery: obsolete `daily_key_pending_removal == current` alongside a dead-PID
    // `FlowRecord(ChangePassword, leftover_id)` clears the obsolete entry first, records
    // `leftover_id`, and refuses with `old_daily_key_pending` (never generic `failed`).
    let cur_id = rig.keys(current_pw).current().id.clone();
    let leftover_pw = strong_password();
    let leftover_file = rig.work.join("leftover.pw");
    fs::write(&leftover_file, &leftover_pw).expect("write leftover pw");
    assert!(
        rig.restic(
            current_pw,
            &[
                "key",
                "add",
                "--new-password-file",
                leftover_file.to_str().unwrap(),
            ]
        )
        .status
        .success()
    );
    let _ = fs::remove_file(&leftover_file);
    let leftover_id = rig.keys(&leftover_pw).current().id.clone();

    rig.fail("fail-remove");
    let pw8 = strong_password();
    let err = rig
        .daemon
        .client
        .change_repository_password(rig.id(), &pw8)
        .expect_err("keep cur_id pending");
    assert_eq!(key_flow_code(&err), "old_daily_key_kept");
    rig.heal("fail-remove");
    rig.daemon
        .client
        .update_destination_password(rig.id(), current_pw)
        .expect("switch back so daily_key_pending_removal == current");
    assert_eq!(
        rig.saved()
            .daily_key_pending_removal
            .as_ref()
            .map(|p| p.key_id.as_str()),
        Some(cur_id.as_str())
    );

    let rt_dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").expect("rt"));
    let flow_dir = rt_dir.join("kestic/key-flows");
    fs::create_dir_all(&flow_dir).expect("flow dir");
    let rec = FlowRecord {
        kind: FlowKind::ChangePassword,
        destination_id: rig.id().to_owned(),
        before_ids: vec![cur_id],
        new_id: Some(leftover_id.clone()),
        started: "2026-12-09T07:00:00Z".to_owned(),
        pid: 4_294_967_294,
    };
    fs::write(
        flow_dir.join(format!("key-flow-{}.json", rig.id())),
        serde_json::to_vec(&rec).expect("rec json"),
    )
    .expect("write rec");

    let err = rig
        .daemon
        .client
        .change_repository_password(rig.id(), &strong_password())
        .expect_err("obsolete pending cleared first, leftover recorded as old_daily_key_pending");
    assert_eq!(
        key_flow_code(&err),
        "old_daily_key_pending",
        "(c) leftover recorded after clearing obsolete current pending"
    );
    assert_eq!(
        rig.saved()
            .daily_key_pending_removal
            .as_ref()
            .map(|p| p.key_id.as_str()),
        Some(leftover_id.as_str()),
        "(c) daily_key_pending_removal now holds leftover_id"
    );
    rig.daemon
        .client
        .remove_key(rig.id(), &leftover_id)
        .expect("(d) RemoveKey cleans up recorded leftover_id");
    assert_eq!(rig.saved().daily_key_pending_removal, None);
    let pw8_id = rig.keys(&pw8).current().id.clone();
    assert!(
        rig.restic(current_pw, &["key", "remove", &pw8_id])
            .status
            .success()
    );
}

fn verify_offer_clear_on_kept(root: &Path, variant: &common::m3::ResticVariant) {
    // (a) `OldDailyKeyOffer` is also cleared on `old_daily_key_kept`.
    let src_off = Rig::start(
        root,
        &variant.sub("offkeptsrc"),
        &variant.bus_name("M7S386OffKS"),
        &variant.bin,
        true,
    );
    let kit_pw_off = strong_password();
    src_off
        .daemon
        .client
        .activate_recovery_kit(src_off.id(), &kit_pw_off, true, "")
        .expect("kit");
    let src_dir = src_off.work.join("src");
    fs::create_dir_all(&src_dir).expect("src");
    fs::write(src_dir.join("a.txt"), "hello").expect("file");
    let b_off =
        Backup::new("Docs", Source::folder(&src_dir), src_off.dest.id.clone()).expect("backup");
    let b_off_id = src_off.daemon.client.add_backup(&b_off).expect("add");
    let orig_id = src_off.keys(&src_off.password).current().id.clone();
    wait_meta_daily_key(
        &variant.bin,
        &src_off.work,
        &src_off.repo,
        &src_off.password,
        &b_off_id,
        &orig_id,
    );
    let repo_off = src_off.repo.clone();
    drop(src_off);

    let sub_off = variant.sub("offkept");
    let work_off = root.join(&sub_off);
    fs::create_dir_all(&work_off).expect("work");
    let wrapper_off = logging_restic(&work_off, &variant.bin);
    let daemon_off = spawn_m3_daemon(
        root,
        M3DaemonOpts::on_request(&sub_off, &variant.bus_name("M7S386OffKept"), &wrapper_off),
    );
    let dest_off =
        Destination::new("OffKept", DestinationKind::Local { path: repo_off }).expect("dest");
    let connected = daemon_off
        .client
        .connect_destination(&dest_off, &kit_pw_off, &BackendSecrets::default(), true)
        .expect("connect");
    let token = connected.removal_token.expect("token");
    let offered_key = connected.old_daily_key.expect("old daily");
    fs::write(work_off.join("fail-remove"), b"").expect("fail-remove");
    let err = daemon_off
        .client
        .change_repository_password(&connected.destination_id, &strong_password())
        .expect_err("old_daily_key_kept");
    assert_eq!(key_flow_code(&err), "old_daily_key_kept");
    let err = daemon_off
        .client
        .remove_old_daily_key(&connected.destination_id, &offered_key.id, &token)
        .expect_err("(a) offer invalidated on old_daily_key_kept");
    assert_dbus_error_name(&err, "net.daester.Kestic.Error.NotFound");
    drop(daemon_off);
}

fn verify_parallel_kit_protection_and_offer_clear(
    root: &Path,
    variant: &common::m3::ResticVariant,
) {
    verify_offer_clear_on_kept(root, variant);
    let label = variant.label;
    // (d) Parallel `recovery_kit_pending_removal` is preserved AND protected during RemoveKey.
    let rig = Rig::start(
        root,
        &variant.sub("parakit"),
        &variant.bus_name("M7S386ParaKit"),
        &variant.bin,
        false,
    );
    let kit_pw = strong_password();
    rig.daemon
        .client
        .activate_recovery_kit(rig.id(), &kit_pw, true, "")
        .expect("kit1");
    let kit_old_id = rig.saved().recovery_kit_key().expect("kit1 id").to_owned();
    let kit_old_entry = rig
        .keys(&rig.password)
        .get(&kit_old_id)
        .expect("entry")
        .clone();
    let kit_pw2 = strong_password();
    rig.fail("fail-remove");
    let _ = rig
        .daemon
        .client
        .activate_recovery_kit(rig.id(), &kit_pw2, true, "");
    rig.heal("fail-remove");
    // Ensure `recovery_kit_pending_removal` holds `kit_old_id` while it is still listed.
    let mut cfg = load_config(&rig.daemon.config_path).expect("cfg");
    let target = cfg
        .destinations
        .iter_mut()
        .find(|d| d.id == rig.dest.id)
        .unwrap();
    if target.pending_kit_removal().is_none() {
        target.set_pending_kit_removal(PendingKeyRemoval {
            key_id: kit_old_entry.id.clone(),
            user_host: kit_old_entry.user_host(),
            created: kit_old_entry.created,
        });
        save_config(&rig.daemon.config_path, &cfg).expect("save");
    }
    let old_daily_id = rig.keys(&rig.password).current().id.clone();
    let pw2 = strong_password();
    let Rig {
        daemon: old_para_daemon,
        bin: para_bin,
        repo: para_repo,
        work: para_work,
        dest: para_dest,
        password: para_pw,
    } = rig;
    old_para_daemon.stop();
    let d2 = spawn_m3_daemon(
        root,
        M3DaemonOpts::on_request(
            &variant.sub("parakit"),
            &variant.bus_name("M7S386ParaKit2"),
            &para_work.join("logging-restic"),
        ),
    );
    let rig = Rig {
        daemon: d2,
        bin: para_bin,
        repo: para_repo,
        work: para_work,
        dest: para_dest,
        password: para_pw,
    };
    rig.fail("fail-remove");
    let err = rig
        .daemon
        .client
        .change_repository_password(rig.id(), &pw2)
        .expect_err("old_daily_key_kept");
    assert_eq!(key_flow_code(&err), "old_daily_key_kept");
    rig.heal("fail-remove");

    // Normal RemoveKey(dest_id, old_daily_id) removes old_daily_id while keeping
    // recovery_kit_pending_removal and `kit_old_id` intact.
    rig.daemon
        .client
        .remove_key(rig.id(), &old_daily_id)
        .expect("(d) RemoveKey preserves parallel recovery_kit_pending_removal");
    assert_eq!(rig.saved().daily_key_pending_removal, None);
    assert_eq!(
        rig.saved().pending_kit_removal().map(|p| p.key_id.as_str()),
        Some(kit_old_id.as_str()),
        "{label}: (d) parallel recovery_kit_pending_removal preserved"
    );
    assert!(
        rig.keys(&pw2).get(&kit_old_id).is_some(),
        "{label}: (d) parallel pending kit key still in repo"
    );

    // If `kit_old_id` disappears during `RemoveKey(dest_id, pending_daily)` -> `staying_key_lost`
    // and `daily_key_pending_removal` is NOT cleared.
    let pw2_id = rig.keys(&pw2).current().id.clone();
    let pw3 = strong_password();
    rig.fail("fail-remove");
    let err = rig
        .daemon
        .client
        .change_repository_password(rig.id(), &pw3)
        .expect_err("old_daily_key_kept");
    assert_eq!(key_flow_code(&err), "old_daily_key_kept");
    rig.heal("fail-remove");
    let pw_file = rig.work.join("parakit-hook.pw");
    fs::write(&pw_file, &pw3).expect("pw");
    let hook = rig.work.join("on-remove");
    fs::write(
        &hook,
        format!(
            "env -u RESTIC_PASSWORD_COMMAND -u RESTIC_PASSWORD {bin} -r {repo} --password-file {pw} key remove {kit}\nrm -f {hook}\n",
            bin = quote_shell(&variant.bin.to_string_lossy()),
            repo = quote_shell(&rig.repo.to_string_lossy()),
            pw = quote_shell(&pw_file.to_string_lossy()),
            kit = quote_shell(&kit_old_id),
            hook = quote_shell(&hook.to_string_lossy()),
        ),
    )
    .expect("hook");
    let err = rig
        .daemon
        .client
        .remove_key(rig.id(), &pw2_id)
        .expect_err("(d) removing daily key when parallel pending kit disappears must fail");
    assert_eq!(
        key_flow_code(&err),
        "staying_key_lost",
        "{label}: (d) parallel pending kit loss triggers staying_key_lost"
    );
    assert_eq!(
        rig.saved()
            .daily_key_pending_removal
            .as_ref()
            .map(|p| p.key_id.as_str()),
        Some(pw2_id.as_str()),
        "{label}: (d) daily_key_pending_removal not cleared on staying_key_lost"
    );
    let _ = fs::remove_file(&pw_file);
}

#[test]
fn ac_m7_386_5_append_only_remove_failure_and_cleanup_via_remove_key() {
    run_isolated_test(
        "ac_m7_386_5_append_only_remove_failure_and_cleanup_via_remove_key",
        "KESTIC_M7_386_5_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::KeyList) {
                verify_append_only_rest_change(root, &variant);
            }
        },
    );
}

#[test]
fn ac_m7_386_5_local_cleanup_deadlock_freedom_and_parallel_kit() {
    run_isolated_test(
        "ac_m7_386_5_local_cleanup_deadlock_freedom_and_parallel_kit",
        "KESTIC_M7_386_5B_INNER",
        |root| {
            for variant in restic_variants_latest() {
                verify_local_cleanup_and_deadlock_freedom(root, &variant);
                verify_parallel_kit_protection_and_offer_clear(root, &variant);
            }
        },
    );
}

fn write_multi_gate_restic(gate_dir: &Path, bin: &Path) -> PathBuf {
    let script = gate_dir.join("multi-gate-restic");
    write_executable(
        &script,
        &format!(
            "#!/bin/sh\n\
             hit() {{\n\
             \x20 touch \"$1\"\n\
             \x20 i=0; while [ ! -f \"$2\" ] && [ $i -lt 300 ]; do sleep 0.05; i=$((i+1)); done\n\
             }}\n\
             case \" $* \" in\n\
             \x20 *\" kestic-meta:\"*) [ -f {g}/arm-meta ] && hit {g}/in-meta {g}/rel-meta ;;\n\
             \x20 *\" backup \"*) [ -f {g}/arm-backup ] && hit {g}/in-backup {g}/rel-backup ;;\n\
             \x20 *\" forget \"*) if [ -f {g}/fail-forget-once ]; then rm -f {g}/fail-forget-once; echo 'unable to create lock in backend' >&2; exit 11; fi\n\
             \x20   [ -f {g}/arm-maint ] && hit {g}/in-maint {g}/rel-maint ;;\n\
             \x20 *\" key add \"*) [ -f {g}/arm-key ] && hit {g}/in-key {g}/rel-key ;;\n\
             \x20 *\" restore \"*) [ -f {g}/arm-restore ] && hit {g}/in-restore {g}/rel-restore ;;\n\
             esac\n\
             exec {bin} \"$@\"\n",
            g = quote_shell(&gate_dir.to_string_lossy()),
            bin = quote_shell(&bin.to_string_lossy()),
        ),
    );
    script
}

fn wait_gate_and_assert_change_err(
    daemon: &M3Daemon,
    dest_id: &str,
    gate_dir: &Path,
    name: &str,
    expected_err: &str,
) {
    let entered = gate_dir.join(format!("in-{name}"));
    let release = gate_dir.join(format!("rel-{name}"));
    wait_until_within(
        Duration::from_secs(15),
        &format!("entered {name} gate"),
        || entered.exists(),
    );
    let err = daemon
        .client
        .change_repository_password(dest_id, &strong_password())
        .expect_err(&format!("ChangeRepositoryPassword during {name} must fail"));
    assert_dbus_error_name(&err, expected_err);
    fs::write(&release, b"").expect("release");
}

fn clear_gate(gate_dir: &Path, name: &str) {
    for p in ["arm", "in", "rel"] {
        let _ = fs::remove_file(gate_dir.join(format!("{p}-{name}")));
    }
}

/// AC-M7-386-6 (a): `ChangeRepositoryPassword` fails with `AlreadyRunning` while Backup,
/// Maintenance, Meta, or KeyFlow holds Z, and with `RestoreRunning` while Restore holds Z.
fn verify_change_rejected_during_active_ops(
    daemon: &M3Daemon,
    gate_dir: &Path,
    dest: &Destination,
    backup_id: &str,
    bin: &Path,
    repo: &Path,
    old_pw: &str,
) -> String {
    let dest_id = dest.id.as_str();
    // 1) Meta run active -> AlreadyRunning.
    fs::write(gate_dir.join("arm-meta"), b"").expect("arm meta");
    wait_gate_and_assert_change_err(
        daemon,
        dest_id,
        gate_dir,
        "meta",
        "net.daester.Kestic.Error.AlreadyRunning",
    );
    wait_until_within(Duration::from_secs(15), "meta done", || {
        daemon.client.get_state().is_ok_and(|s| {
            s.recent_runs
                .iter()
                .any(|r| matches!(r.kind(), RunKind::Meta { .. }) && r.status() == RunStatus::Ok)
        })
    });
    clear_gate(gate_dir, "meta");

    // 2) Backup run active -> AlreadyRunning (also fail forget once so maintenance has work).
    fs::write(gate_dir.join("arm-backup"), b"").expect("arm backup");
    fs::write(gate_dir.join("fail-forget-once"), b"").expect("fail forget once");
    let run_id = daemon.client.start_backup(backup_id).expect("start backup");
    wait_gate_and_assert_change_err(
        daemon,
        dest_id,
        gate_dir,
        "backup",
        "net.daester.Kestic.Error.AlreadyRunning",
    );
    wait_until_within(Duration::from_secs(20), "backup done", || {
        daemon
            .client
            .get_run_detail(&run_id)
            .is_ok_and(|d| matches!(d.run.status(), RunStatus::Ok | RunStatus::Warning))
    });
    wait_no_active_runs(daemon);
    clear_gate(gate_dir, "backup");

    // 3) Maintenance run active -> AlreadyRunning (wait for post-backup meta recheck to clear).
    fs::write(gate_dir.join("arm-maint"), b"").expect("arm maint");
    let mut maint_id = String::new();
    wait_until_within(
        Duration::from_secs(15),
        "start maintenance after recheck",
        || match daemon.client.run_destination_maintenance(dest_id) {
            Ok(id) => {
                maint_id = id;
                true
            }
            Err(_) => false,
        },
    );
    wait_gate_and_assert_change_err(
        daemon,
        dest_id,
        gate_dir,
        "maint",
        "net.daester.Kestic.Error.AlreadyRunning",
    );
    wait_until_within(Duration::from_secs(20), "maintenance done", || {
        daemon
            .client
            .get_run_detail(&maint_id)
            .is_ok_and(|d| d.run.status() == RunStatus::Ok)
    });
    wait_no_active_runs(daemon);
    clear_gate(gate_dir, "maint");

    // 4) KeyFlow (`ActivateRecoveryKit`) active -> AlreadyRunning.
    fs::write(gate_dir.join("arm-key"), b"").expect("arm key");
    let client_kit = daemon.client.clone();
    let d_id = dest_id.to_owned();
    let kit_handle = std::thread::spawn(move || {
        client_kit.activate_recovery_kit(&d_id, &strong_password(), true, "")
    });
    wait_gate_and_assert_change_err(
        daemon,
        dest_id,
        gate_dir,
        "key",
        "net.daester.Kestic.Error.AlreadyRunning",
    );
    kit_handle.join().expect("join").expect("kit finished");
    clear_gate(gate_dir, "key");

    // 5) Restore run active -> RestoreRunning.
    let pw_file = gate_dir.join("snap.pw");
    fs::write(&pw_file, old_pw).expect("pw");
    let snaps_out = Command::new(bin)
        .args([
            "-r",
            repo.to_str().unwrap(),
            "--password-file",
            pw_file.to_str().unwrap(),
            "snapshots",
            "--json",
            "--no-lock",
        ])
        .env("RESTIC_CACHE_DIR", gate_dir.join("cache"))
        .output()
        .expect("snapshots");
    fs::remove_file(&pw_file).expect("rm");
    let snaps: Vec<serde_json::Value> = serde_json::from_slice(&snaps_out.stdout).expect("json");
    let snap_id = snaps
        .iter()
        .find(|s| {
            !s["tags"].as_array().is_some_and(|tags| {
                tags.iter()
                    .any(|t| t.as_str().is_some_and(|v| v.starts_with("kestic-meta:")))
            })
        })
        .and_then(|s| s["id"].as_str())
        .expect("backup snap id")
        .to_owned();

    let restore_dir = gate_dir.join("restore-a");
    fs::create_dir_all(&restore_dir).expect("mkdir");
    fs::write(gate_dir.join("arm-restore"), b"").expect("arm restore");
    let restore_run = daemon
        .client
        .start_restore(&RestoreRequest {
            destination_id: dest_id.to_owned(),
            snapshot_id: snap_id.clone(),
            selection: vec![],
            target: RestoreTarget::NewFolder {
                dir: restore_dir.to_string_lossy().into_owned(),
            },
            overwrite: RestoreOverwrite::Always,
            preview_id: None,
        })
        .expect("start restore");
    wait_gate_and_assert_change_err(
        daemon,
        dest_id,
        gate_dir,
        "restore",
        "net.daester.Kestic.Error.RestoreRunning",
    );
    wait_until_within(Duration::from_secs(20), "restore done", || {
        daemon
            .client
            .get_run_detail(&restore_run)
            .is_ok_and(|d| d.run.status() == RunStatus::Ok)
    });
    clear_gate(gate_dir, "restore");
    snap_id
}

/// AC-M7-386-6 (a)-(b) + Row 10 restart recovery: deterministic gate verifies `(a)` rejection
/// during Backup/Maintenance/Meta/KeyFlow (`AlreadyRunning`) & Restore (`RestoreRunning`), `(b)`
/// rejection of all concurrent mutations + `StartAllBackups` skipping Z + `StartRestore` waiting
/// until post-processing finishes, and restart cleanup of orphaned `pw-*` files.
#[test]
fn ac_m7_386_6_destination_claims_exclusivity_and_restart_recovery() {
    run_isolated_test(
        "ac_m7_386_6_destination_claims_exclusivity_and_restart_recovery",
        "KESTIC_M7_386_6_INNER",
        |root| {
            let variant = restic_variants_latest().into_iter().next().expect("restic");
            let work = root.join("excl");
            fs::create_dir_all(&work).expect("work");
            let gate_restic = write_multi_gate_restic(&work, &variant.bin);

            let bus = "net.daester.KesticM7S386Excl";
            let daemon = spawn_m3_daemon(
                root,
                M3DaemonOpts {
                    enable_meta_snapshots: true,
                    enable_scheduler: true,
                    ..M3DaemonOpts::on_request("excl", bus, &gate_restic)
                },
            );
            let repo = work.join("repo");
            let (dest, old_pw) =
                add_local_destination(&daemon.client, &variant.bin, &repo, "Excl", |_| {});
            let src = work.join("src");
            fs::create_dir_all(&src).expect("src");
            fs::write(src.join("x.txt"), "data").expect("file");
            let backup =
                Backup::new("Docs", Source::folder(&src), dest.id.clone()).expect("backup");
            let backup_id = daemon.client.add_backup(&backup).expect("add backup");

            // (a) Verify ChangeRepositoryPassword is rejected during every active op on Z.
            let snap_id = verify_change_rejected_during_active_ops(
                &daemon,
                &work,
                &dest,
                &backup_id,
                &variant.bin,
                &repo,
                &old_pw,
            );
            // Step 4 (`activate_recovery_kit`) reset `kestic-meta`; wait until the scheduler
            // finishes rewriting it so (b)'s `ChangeRepositoryPassword` enters `key add` cleanly.
            wait_until_within(
                Duration::from_secs(20),
                "post-kit meta rewrite finished",
                || {
                    daemon.client.get_state().is_ok_and(|s| {
                        s.backups.iter().all(|b| !b.meta_pending)
                            && s.recent_runs.iter().all(|r| {
                                !matches!(r.status(), RunStatus::Pending | RunStatus::Running)
                            })
                    })
                },
            );

            // Record a pending kit key on `dest` (via a restarted daemon reading updated config)
            // so `RemoveKey` passes its pre-claim slot check and hits `AlreadyRunning`.
            let kit_id = load_config(&daemon.config_path)
                .expect("cfg")
                .destination(&dest.id)
                .and_then(|d| d.recovery_kit_key().map(str::to_owned))
                .expect("kit_id from step 4");
            let pending_kit_id = "ab".repeat(32);
            let cfg_path = daemon.config_path.clone();
            daemon.stop();
            let mut cfg = load_config(&cfg_path).expect("cfg");
            cfg.destinations
                .iter_mut()
                .find(|d| d.id == dest.id)
                .unwrap()
                .set_pending_kit_removal(PendingKeyRemoval {
                    key_id: pending_kit_id.clone(),
                    user_host: "kestic@box".to_owned(),
                    created: "2026-11-01 10:00:00".to_owned(),
                });
            save_config(&cfg_path, &cfg).expect("save pending kit");
            let daemon = spawn_m3_daemon(
                root,
                M3DaemonOpts::on_request("excl", "net.daester.KesticM7S386ExclB", &gate_restic),
            );

            verify_concurrent_calls_and_queued_restore(&ConcurrentCtx {
                daemon: &daemon,
                work: &work,
                dest: &dest,
                backup_id: &backup_id,
                old_pw: &old_pw,
                kit_id: &kit_id,
                pending_kit_id: &pending_kit_id,
                snap_id: &snap_id,
                bin: &variant.bin,
                repo: &repo,
            });
            verify_restart_orphan_cleanup(root, &dest, &variant.bin, daemon);
        },
    );
}

struct ConcurrentCtx<'a> {
    daemon: &'a M3Daemon,
    work: &'a Path,
    dest: &'a Destination,
    backup_id: &'a str,
    old_pw: &'a str,
    kit_id: &'a str,
    pending_kit_id: &'a str,
    snap_id: &'a str,
    bin: &'a Path,
    repo: &'a Path,
}

fn assert_concurrent_mutations_rejected(ctx: &ConcurrentCtx<'_>) {
    let daemon = ctx.daemon;
    let dest = ctx.dest;
    let err = daemon
        .client
        .change_repository_password(dest.id.as_str(), "")
        .expect_err("empty password must fail with InvalidPassword even while claimed");
    assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidPassword");

    let mut edited_dest = dest.clone();
    edited_dest.name = "Renamed".to_owned();
    let rev = daemon
        .client
        .get_state()
        .expect("state")
        .destinations
        .into_iter()
        .find(|d| d.destination.id == dest.id)
        .expect("dest")
        .revision;
    for (label, res) in [
        (
            "second ChangeRepositoryPassword",
            daemon
                .client
                .change_repository_password(dest.id.as_str(), &strong_password()),
        ),
        (
            "ActivateRecoveryKit",
            daemon.client.activate_recovery_kit(
                dest.id.as_str(),
                &strong_password(),
                true,
                ctx.kit_id,
            ),
        ),
        (
            "RemoveKey",
            daemon
                .client
                .remove_key(dest.id.as_str(), ctx.pending_kit_id),
        ),
        (
            "UpdateDestination",
            daemon
                .client
                .update_destination(
                    &edited_dest,
                    "connect",
                    "",
                    &BackendSecrets::default(),
                    false,
                    &rev,
                )
                .map(|_| ()),
        ),
        (
            "UpdateDestinationPassword",
            daemon
                .client
                .update_destination_password(dest.id.as_str(), ctx.old_pw),
        ),
        (
            "StartBackup",
            daemon.client.start_backup(ctx.backup_id).map(|_| ()),
        ),
        (
            "StartBackupOverride",
            daemon
                .client
                .start_backup_override(ctx.backup_id)
                .map(|_| ()),
        ),
        (
            "RunDestinationMaintenance",
            daemon
                .client
                .run_destination_maintenance(dest.id.as_str())
                .map(|_| ()),
        ),
        (
            "UnlockDestination",
            daemon
                .client
                .unlock_destination(dest.id.as_str())
                .map(|_| ()),
        ),
        (
            "RemoveDestination",
            daemon.client.remove_destination(dest.id.as_str()),
        ),
    ] {
        let err = res.expect_err(label);
        assert_dbus_error_name(&err, "net.daester.Kestic.Error.AlreadyRunning");
    }
    let adopt_err = daemon
        .client
        .adopt_backups(dest.id.as_str(), &["aaaaaaaa"])
        .expect_err("AdoptBackups during ChangeRepositoryPassword must fail");
    assert_eq!(
        adopt_err.code(),
        ServiceErrorCode::AlreadyRunning,
        "(b) AdoptBackups returns AlreadyRunning"
    );
}

fn verify_concurrent_calls_and_queued_restore(ctx: &ConcurrentCtx<'_>) {
    let daemon = ctx.daemon;
    let work = ctx.work;
    let dest = ctx.dest;
    fs::write(work.join("arm-key"), b"").expect("arm key");
    let client_bg = daemon.client.clone();
    let dest_id = dest.id.as_str().to_owned();
    let new_pw_bg = strong_password();
    let new_pw_check = new_pw_bg.clone();
    let handle =
        std::thread::spawn(move || client_bg.change_repository_password(&dest_id, &new_pw_bg));

    wait_until_within(Duration::from_secs(10), "entered key add gate", || {
        work.join("in-key").exists()
    });

    assert_concurrent_mutations_rejected(ctx);

    let all = daemon.client.start_all_backups().expect("start all");
    assert!(
        all.started_run_ids.is_empty(),
        "(b) StartAllBackups skips Z"
    );
    assert!(
        all.queued_backup_ids.is_empty(),
        "(b) StartAllBackups does not queue Z"
    );
    assert!(
        all.skipped.iter().any(|s| s.backup_id == ctx.backup_id),
        "(b) StartAllBackups skips Z: {:?}",
        all.skipped
    );

    let restore_b_dir = work.join("restore-b");
    fs::create_dir_all(&restore_b_dir).expect("mkdir");
    let queued_restore_id = daemon
        .client
        .start_restore(&RestoreRequest {
            destination_id: dest.id.as_str().to_owned(),
            snapshot_id: ctx.snap_id.to_owned(),
            selection: vec![],
            target: RestoreTarget::NewFolder {
                dir: restore_b_dir.to_string_lossy().into_owned(),
            },
            overwrite: RestoreOverwrite::Always,
            preview_id: None,
        })
        .expect("(b) StartRestore queues during ChangeRepositoryPassword");
    assert_eq!(
        daemon
            .client
            .get_run_detail(&queued_restore_id)
            .expect("detail")
            .run
            .status(),
        RunStatus::Pending,
        "(b) queued restore waits while ChangeRepositoryPassword runs"
    );

    fs::write(work.join("rel-key"), b"").expect("release");
    handle
        .join()
        .expect("join")
        .expect("ChangeRepositoryPassword finishes");
    clear_gate(work, "key");
    wait_until_within(
        Duration::from_secs(20),
        "queued restore runs to Ok after ChangeRepositoryPassword",
        || {
            daemon
                .client
                .get_run_detail(&queued_restore_id)
                .is_ok_and(|d| d.run.status() == RunStatus::Ok)
        },
    );
    let state_after_restore = daemon.client.get_state().expect("state after restore");
    assert!(
        !state_after_restore
            .destinations
            .iter()
            .find(|d| d.destination.id == dest.id)
            .expect("dest summary")
            .busy,
        "(b) destination summary busy is false once ChangeRepositoryPassword and queued restore finish"
    );
    let saved = load_config(&daemon.config_path)
        .expect("cfg")
        .destination(&dest.id)
        .cloned()
        .expect("dest");
    assert_eq!(saved.daily_key_pending_removal, None);
    assert!(
        Command::new(ctx.bin)
            .args([
                "-r",
                ctx.repo.to_str().unwrap(),
                "snapshots",
                "--json",
                "--no-lock"
            ])
            .env("RESTIC_PASSWORD", &new_pw_check)
            .env("RESTIC_CACHE_DIR", work.join("cache"))
            .status()
            .expect("snapshots")
            .success(),
        "(b) new password active after restore"
    );
}

fn verify_restart_orphan_cleanup(root: &Path, dest: &Destination, bin: &Path, daemon: M3Daemon) {
    // Row 10: simulated interrupted `ChangePassword` record + orphaned `pw-*` file from a
    // dead PID cleaned on daemon restart.
    let rt_dir = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").expect("rt"));
    let key_rt = KeyRuntimeDir::open(Some(rt_dir.as_os_str())).expect("key rt");
    let orphan_pw = key_rt.password_dir().join("pw-4294967294-deadbeef");
    fs::write(&orphan_pw, "stale").expect("orphan");
    let rec = FlowRecord {
        kind: FlowKind::ChangePassword,
        destination_id: dest.id.as_str().to_owned(),
        before_ids: vec![],
        new_id: None,
        started: "2026-12-09T07:00:00Z".to_owned(),
        pid: 4_294_967_294,
    };
    fs::write(
        rt_dir
            .join("kestic/key-flows")
            .join(format!("key-flow-{}.json", dest.id.as_str())),
        serde_json::to_vec(&rec).expect("json"),
    )
    .expect("write record");
    drop(daemon);

    let restarted = spawn_m3_daemon(
        root,
        M3DaemonOpts::on_request("excl", "net.daester.KesticM7S386Restart", bin),
    );
    assert!(
        !orphan_pw.exists(),
        "Row 10: orphaned pw-* file cleaned at daemon start"
    );
    assert!(restarted.client.get_state().is_ok());
}
