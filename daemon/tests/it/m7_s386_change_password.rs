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
use kestic_core::model::{Backup, Destination, DestinationKind, RunStatus, Source};
use kestic_core::restic::quote_shell;
use kestic_core::secrets::SecretStore;
use kestic_daemon::dbus_api::{BackendSecrets, KesticDbusError};
use kestic_i18n::codes::ServiceErrorCode;
use kestic_test_support::config::load_config;
use kestic_test_support::password::{assert_no_secret, strong_password};
use kestic_test_support::process::KillOnDrop;
use kestic_test_support::tools::{
    free_loopback_port, rest_server_binary, wait_listening, write_executable,
};
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::Arc;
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
    let delkit_id = nokit.saved().recovery_kit_key_id.expect("kit");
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
                let kit_id = rig.saved().recovery_kit_key_id.expect("kit recorded");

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
                        .is_ok_and(|r| r.run.status == RunStatus::Ok)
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
                        .is_ok_and(|r| r.run.status == RunStatus::Ok)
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

                // Also works with no recovery kit & externally deleted recovery kit.
                verify_no_kit_and_deleted_kit(root, &variant);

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
            let orig_kit_id = cfg
                .destinations
                .iter_mut()
                .find(|d| d.id == rig.dest.id)
                .unwrap()
                .recovery_kit_key_id
                .replace(current_id);
            save_config(&rig.daemon.config_path, &cfg).expect("save cfg");
            let rig_kit_eq = spawn_m3_daemon(
                root,
                M3DaemonOpts::on_request("val", "net.daester.KesticM7S386Val2", &variant.bin),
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
            drop(rig_kit_eq);

            // Restore kit id; make `$XDG_RUNTIME_DIR` world-accessible (`0o777`) -> `runtime_dir_unusable`.
            let mut cfg = load_config(&rig.daemon.config_path).expect("cfg");
            cfg.destinations
                .iter_mut()
                .find(|d| d.id == rig.dest.id)
                .unwrap()
                .recovery_kit_key_id = orig_kit_id;
            save_config(&rig.daemon.config_path, &cfg).expect("save cfg");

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
        },
    );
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

                // Combined `read_only = true` + `password_via_env = true` -> `ReadOnlyDestination`.
                let mut cfg = load_config(&rig.daemon.config_path).expect("cfg");
                let target = cfg
                    .destinations
                    .iter_mut()
                    .find(|d| d.id == rig.dest.id)
                    .unwrap();
                target.read_only = true;
                target.password_via_env = true;
                save_config(&rig.daemon.config_path, &cfg).expect("save ro");
                let ro_daemon = spawn_m3_daemon(
                    root,
                    M3DaemonOpts::on_request(&sub, &variant.bus_name("M7S386Ro"), &variant.bin),
                );
                let err = ro_daemon
                    .client
                    .change_repository_password(rig.id(), &strong_password())
                    .expect_err("read_only must refuse");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.ReadOnlyDestination");
            }
        },
    );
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
                rig.heal("fail-proof");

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
                    "{label}: (c) SecretStoreLocked"
                );
                assert_eq!(rig.opens(&rig.password), Some(0), "{label}: (c) old valid");
            }
        },
    );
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
        saved.recovery_kit_pending_removal, None,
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
        false,
    );
    let kit_pw = strong_password();
    rig.daemon
        .client
        .activate_recovery_kit(rig.id(), &kit_pw, true, "")
        .expect("kit");
    let kit_id = rig.saved().recovery_kit_key_id.expect("kit id");
    let old_id = rig.keys(&rig.password).current().id.clone();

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
    rig.heal("fail-remove");

    let err = rig
        .daemon
        .client
        .remove_key(rig.id(), &kit_id)
        .expect_err("RemoveKey must refuse kit ID");
    assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidInput");

    rig.daemon
        .client
        .remove_key(rig.id(), &old_id)
        .expect("RemoveKey removes pending old daily key");
    assert_eq!(rig.saved().daily_key_pending_removal, None);
    assert_eq!(rig.opens(&rig.password), Some(12), "{label}: (d) old gone");
    assert_eq!(rig.opens(&pw2), Some(0), "{label}: (d) new works");
    assert_eq!(rig.opens(&kit_pw), Some(0), "{label}: (d) kit intact");

    rig.fail("fail-remove");
    let pw3 = strong_password();
    let pw2_id = rig.keys(&pw2).current().id.clone();
    let err = rig
        .daemon
        .client
        .change_repository_password(rig.id(), &pw3)
        .expect_err("second remove fail");
    assert_eq!(key_flow_code(&err), "old_daily_key_kept");
    rig.heal("fail-remove");
    rig.daemon
        .client
        .update_destination_password(rig.id(), &pw2)
        .expect("switch back to pw2");
    assert_eq!(
        rig.saved()
            .daily_key_pending_removal
            .as_ref()
            .map(|p| p.key_id.as_str()),
        Some(pw2_id.as_str())
    );
    let pw4 = strong_password();
    rig.daemon
        .client
        .change_repository_password(rig.id(), &pw4)
        .expect("no deadlock after switching back to pending key");
    assert_eq!(rig.opens(&pw4), Some(0));
    assert_eq!(rig.saved().daily_key_pending_removal, None);
}

#[test]
fn ac_m7_386_5_append_only_remove_failure_and_cleanup_via_remove_key() {
    run_isolated_test(
        "ac_m7_386_5_append_only_remove_failure_and_cleanup_via_remove_key",
        "KESTIC_M7_386_5_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::KeyList) {
                verify_append_only_rest_change(root, &variant);
                verify_local_cleanup_and_deadlock_freedom(root, &variant);
            }
        },
    );
}

/// AC-M7-386-6 (a)-(b) + Row 10 restart recovery: deterministic gate holds
/// `ChangeRepositoryPassword` mid-flow so concurrent D-Bus mutations return `AlreadyRunning`,
/// `StartAllBackups` skips the destination, and restart cleans orphaned `pw-*` files.
#[test]
fn ac_m7_386_6_destination_claims_exclusivity_and_restart_recovery() {
    run_isolated_test(
        "ac_m7_386_6_destination_claims_exclusivity_and_restart_recovery",
        "KESTIC_M7_386_6_INNER",
        |root| {
            let variant = restic_variants_latest().into_iter().next().expect("restic");
            let work = root.join("excl");
            fs::create_dir_all(&work).expect("work");
            let entered = work.join("in-key-add");
            let release = work.join("release-key-add");
            let gate_restic = work.join("gate-restic");
            write_executable(
                &gate_restic,
                &format!(
                    "#!/bin/sh\n\
                     case \" $* \" in\n\
                     \x20 *\" key add \"*)\n\
                     \x20   touch {entered}\n\
                     \x20   i=0; while [ ! -f {release} ] && [ $i -lt 300 ]; do sleep 0.05; i=$((i+1)); done\n\
                     \x20   ;;\n\
                     esac\n\
                     exec {bin} \"$@\"\n",
                    entered = quote_shell(&entered.to_string_lossy()),
                    release = quote_shell(&release.to_string_lossy()),
                    bin = quote_shell(&variant.bin.to_string_lossy()),
                ),
            );

            let bus = "net.daester.KesticM7S386Excl";
            let daemon = spawn_m3_daemon(root, M3DaemonOpts::on_request("excl", bus, &gate_restic));
            let repo = work.join("repo");
            let (dest, old_pw) =
                add_local_destination(&daemon.client, &variant.bin, &repo, "Excl", |_| {});
            let src = work.join("src");
            fs::create_dir_all(&src).expect("src");
            fs::write(src.join("x.txt"), "data").expect("file");
            let backup =
                Backup::new("Docs", Source::folder(&src), dest.id.clone()).expect("backup");
            let backup_id = daemon.client.add_backup(&backup).expect("add backup");

            let client_bg = daemon.client.clone();
            let dest_id = dest.id.as_str().to_owned();
            let new_pw_bg = strong_password();
            let handle = std::thread::spawn(move || {
                client_bg.change_repository_password(&dest_id, &new_pw_bg)
            });

            wait_until_within(Duration::from_secs(10), "entered key add gate", || {
                entered.exists()
            });

            // (a) InvalidPassword still wins BEFORE DestinationClaims even under contention!
            let err = daemon
                .client
                .change_repository_password(dest.id.as_str(), "")
                .expect_err("empty password must fail with InvalidPassword even while claimed");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidPassword");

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
                        "",
                    ),
                ),
                (
                    "UpdateDestinationPassword",
                    daemon
                        .client
                        .update_destination_password(dest.id.as_str(), &old_pw),
                ),
                (
                    "StartBackup",
                    daemon.client.start_backup(&backup_id).map(|_| ()),
                ),
                (
                    "StartBackupOverride",
                    daemon.client.start_backup_override(&backup_id).map(|_| ()),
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

            let all = daemon.client.start_all_backups().expect("start all");
            assert!(
                all.started_run_ids.is_empty(),
                "(b) StartAllBackups skips Z"
            );

            fs::write(&release, b"").expect("release");
            handle
                .join()
                .expect("join")
                .expect("ChangeRepositoryPassword finishes");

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
                M3DaemonOpts::on_request("excl", "net.daester.KesticM7S386Restart", &variant.bin),
            );
            assert!(
                !orphan_pw.exists(),
                "Row 10: orphaned pw-* file cleaned at daemon start"
            );
            assert!(restarted.client.get_state().is_ok());
        },
    );
}
