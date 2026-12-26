// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! `ChangeRepositoryPassword` and `RemoveKey` (`M7-#386` / `FR-41a`) over D-Bus against real
//! restic.

use crate::common;

use super::{LockOnSetStore, repo_keys, wait_daemon_idle, write_meta_snapshot_raw};
use common::VersionDependent;
use common::daemon_rig::{TestDaemon, TestDaemonOpts, spawn_test_daemon};
use common::fakes::LockableSecretStore;
use common::fixtures::add_local_destination;
use common::isolation::{
    ResticVariant, isolated_secret_store, latest_variant, restic_variants_all, run_isolated_test,
};
use common::key_flow::{key_flow_code, logging_restic};
use common::restic_spy::KillOnDrop;
use common::state_wait::assert_dbus_error_name;
use kestic_core::config::save_config;
use kestic_core::keys::files::{FlowKind, FlowRecord, KeyRuntimeDir};
use kestic_core::keys::list::{KeyId, KeyList};
use kestic_core::meta_snapshot::{MetaDocument, MetaKeys};
use kestic_core::model::{
    ActiveRecoveryKit, Backup, Destination, DestinationId, DestinationKind, RunKind, RunStatus,
    Source,
};
use kestic_core::restic::quote_shell;
use kestic_core::restore::RestoreTarget;
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_daemon::dbus_api::{BackendSecrets, KesticDbusError, RestoreRequest};
use kestic_i18n::codes::{RestoreOverwrite, ServiceErrorCode};
use kestic_test_support::config::load_config;
use kestic_test_support::password::{assert_no_secret, strong_password};
use kestic_test_support::repo_template::{add_test_key, copy_template_repo_with_passwords};
use kestic_test_support::tools::{
    free_loopback_port, rest_server_binary, wait_listening, write_executable,
};
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::Arc;
use std::time::Duration;

struct Rig {
    daemon: TestDaemon,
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
        let daemon = spawn_test_daemon(
            root,
            TestDaemonOpts {
                enable_meta_snapshots: enable_meta,
                enable_scheduler: enable_meta,
                ..TestDaemonOpts::on_request(sub, bus, &wrapper)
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
            serde_json::from_slice::<MetaDocument>(&dump.stdout).is_ok_and(|doc| {
                doc.keys.daily_key_id.as_ref().map(KeyId::as_str) == Some(expected_key_id)
            })
        },
    );
    fs::remove_file(&pw_file).expect("rm");
}

fn wait_no_active_runs(daemon: &TestDaemon) {
    wait_until_within(Duration::from_secs(20), "no active runs on daemon", || {
        daemon.client.get_state().is_ok_and(|s| {
            s.destinations.iter().all(|d| !d.busy)
                && s.recent_runs
                    .iter()
                    .all(|r| !matches!(r.status(), RunStatus::Pending | RunStatus::Running))
        })
    });
}

fn wait_backup_ok(daemon: &TestDaemon, run_id: &str) {
    wait_until_within(Duration::from_secs(30), "backup ok", || {
        daemon
            .client
            .get_run_detail(run_id)
            .is_ok_and(|r| r.run.status() == RunStatus::Ok)
    });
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
        .map(|e| e.id.to_string())
        .collect();
    ids.sort();
    ids
}

/// AC-M7-386-1 (a)-(f) against real restic **0.18.0 and latest**: happy path with recovery kit +
/// another computer's key + `kestic-meta` rewrite (`daily_key_id == new_id`).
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

                let other_id = add_test_key(&rig.repo, &rig.password, &other_pw, Some("other-pc"));
                let old_id = rig.keys(&rig.password).current().id.to_string();

                let src = rig.work.join("src");
                fs::create_dir_all(&src).expect("src");
                fs::write(src.join("a.txt"), "hello").expect("file");
                let backup =
                    Backup::new("Docs", Source::folder(&src), rig.dest.id.clone()).expect("backup");
                let backup_id = rig.daemon.client.add_backup(&backup).expect("add backup");
                wait_daemon_idle(&rig.daemon.client, "initial metadata snapshot settled");
                let run_id = rig
                    .daemon
                    .client
                    .start_backup(&backup_id)
                    .expect("start backup");
                wait_backup_ok(&rig.daemon, &run_id);
                wait_daemon_idle(&rig.daemon.client, "post-backup metadata recheck settled");

                rig.daemon
                    .client
                    .change_repository_password(rig.id(), &new_pw)
                    .expect("(a)-(d) ChangeRepositoryPassword");

                let new_id = rig.keys(&new_pw).current().id.to_string();
                assert_ne!(new_id, old_id, "{label}: (a) new_id != old_id");
                assert_eq!(
                    rig.opens(&rig.password),
                    Some(12),
                    "{label}: (d) old Exit 12"
                );
                assert_eq!(rig.opens(&new_pw), Some(0), "{label}: (d) new opens");
                assert_eq!(rig.opens(&kit_pw), Some(0), "{label}: (e) kit opens");
                assert_eq!(rig.opens(&other_pw), Some(0), "{label}: (f) other opens");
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
                assert_eq!(rig.saved().daily_key_pending_removal, None);

                wait_daemon_idle(
                    &rig.daemon.client,
                    "post-password-change metadata snapshot settled",
                );
                wait_meta_daily_key(
                    &variant.bin,
                    &rig.work,
                    &rig.repo,
                    &new_pw,
                    &backup_id,
                    &new_id,
                );

                let run2 = rig
                    .daemon
                    .client
                    .start_backup(&backup_id)
                    .expect("second backup with new stored password");
                wait_backup_ok(&rig.daemon, &run2);
                wait_daemon_idle(&rig.daemon.client, "post-second-backup settled");

                let calls = rig.calls().join("\n");
                let cfg_text = fs::read_to_string(&rig.daemon.config_path).expect("config");
                for secret in [&rig.password, &new_pw, &kit_pw, &other_pw] {
                    assert_no_secret(&calls, secret, "calls.log");
                    assert_no_secret(&cfg_text, secret, "config.toml");
                }
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M7-386-1: `ChangeRepositoryPassword` succeeds for destinations without a recovery kit and
/// when a recorded kit was externally deleted.
#[test]
fn ac_m7_386_1_no_kit_and_externally_deleted_kit() {
    run_isolated_test(
        "ac_m7_386_1_no_kit_and_externally_deleted_kit",
        "KESTIC_M7_386_1_NOKIT_INNER",
        |root| {
            let variant = latest_variant();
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
            nokit.daemon.stop();
        },
    );
}

/// AC-M7-386-1: `ChangeRepositoryPassword` invalidates an active `OldDailyKeyOffer` and clears
/// prior `meta.retry_gates` so the scheduler rewrites `kestic-meta` without another backup.
#[test]
fn ac_m7_386_1_offer_invalidation_and_retry_gate_meta() {
    run_isolated_test(
        "ac_m7_386_1_offer_invalidation_and_retry_gate_meta",
        "KESTIC_M7_386_1_OFFER_INNER",
        |root| {
            let variant = latest_variant();
            let sub = variant.sub("offer");
            let work = root.join(&sub);
            fs::create_dir_all(&work).expect("work");
            let repo = work.join("src-repo");
            let old_daily_pw = strong_password();
            let kit_pw = strong_password();
            let tpl = copy_template_repo_with_passwords(
                &variant.bin,
                &repo,
                &old_daily_pw,
                Some(&kit_pw),
            );
            let old_daily_id = KeyId::parse(&tpl.daily_key_id).expect("old daily key id");
            let kit_id =
                KeyId::parse(tpl.kit_key_id.as_deref().expect("kit key id")).expect("kit key id");
            let src_dir = work.join("meta-src");
            fs::create_dir_all(&src_dir).expect("meta-src");
            fs::write(src_dir.join("a.txt"), "hello").expect("file");
            let src_dest = Destination::new("Src", DestinationKind::Local { path: repo.clone() })
                .expect("dest");
            let src_backup =
                Backup::new("Docs", Source::folder(&src_dir), src_dest.id).expect("backup");
            let meta_doc = MetaDocument::new(
                &src_backup,
                MetaKeys {
                    daily_key_id: Some(old_daily_id),
                    recovery_key_id: Some(kit_id),
                },
            );
            write_meta_snapshot_raw(
                &variant.bin,
                &repo,
                &old_daily_pw,
                src_backup.id.as_str(),
                &meta_doc.to_bytes(),
                "2026-11-30 12:00:00",
                &work,
            );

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
            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts {
                    enable_meta_snapshots: true,
                    enable_scheduler: true,
                    ..TestDaemonOpts::on_request(&sub, &variant.bus_name("M7S386Offer"), &wrapper)
                },
            );
            let dest = Destination::new("Connected", DestinationKind::Local { path: repo.clone() })
                .expect("dest");
            let connected = daemon
                .client
                .connect_destination(&dest, &kit_pw, &BackendSecrets::default(), true)
                .expect("connect with recovery passphrase");
            let offer_token = connected.removal_token.expect("offer token");
            let old_daily_key = connected.old_daily_key.expect("old daily key");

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
                    state.recent_runs.iter().any(|r| {
                        matches!(r.kind(), RunKind::Meta { .. }) && r.status() == RunStatus::Error
                    })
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

            let rotated_id = repo_keys(&variant.bin, &repo, &rotated_pw, &work)
                .current()
                .id
                .clone();
            wait_meta_daily_key(
                &variant.bin,
                &work,
                &repo,
                &rotated_pw,
                &backup_id,
                rotated_id.as_str(),
            );
            wait_daemon_idle(&daemon.client, "post-rotation metadata snapshot settled");
            daemon.stop();
        },
    );
}

/// AC-M7-386-2 (a)-(d): invalid passwords, `password_in_use`, `removal_refused`,
/// `stored_password_wrong`, `runtime_dir_unusable` (fail closed), and secret hygiene across D-Bus
/// errors, `/proc/<pid>/cmdline`, `key-flow-*.json`, and `history.db`.
#[test]
fn ac_m7_386_2_validation_password_in_use_and_no_secret_leak() {
    run_isolated_test(
        "ac_m7_386_2_validation_password_in_use_and_no_secret_leak",
        "KESTIC_M7_386_2_INNER",
        |root| {
            let variant = latest_variant();
            let rig = Rig::start(
                root,
                "val",
                "net.daester.KesticM7S386Val",
                &variant.bin,
                false,
            );
            let calls_before = rig.calls().len();

            let sample = strong_password();
            for bad in [
                String::new(),
                format!(" {sample}"),
                format!("{sample} "),
                format!("\u{feff}{sample}"),
                format!("{sample}\nmore"),
                format!("{sample}\tmore"),
                format!("{sample}{}", "a".repeat(1025)),
            ] {
                let err = rig
                    .daemon
                    .client
                    .change_repository_password(rig.id(), &bad)
                    .expect_err("invalid");
                assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidPassword");
                if !bad.is_empty() {
                    assert_no_secret(&format!("{err:?}"), &sample, "dbus error");
                }
            }
            assert_eq!(rig.calls().len(), calls_before);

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
                    .expect_err("existing");
                assert_eq!(key_flow_code(&err), "password_in_use");
                assert_no_secret(&format!("{err:?}"), existing, "dbus error");
            }
            assert_eq!(
                rig.calls().iter().filter(|c| c.contains("key add")).count(),
                adds_before
            );

            let mut cfg = load_config(&rig.daemon.config_path).expect("cfg");
            let current_id = rig.keys(&rig.password).current().id.to_string();
            let dest_mut = cfg
                .destinations
                .iter_mut()
                .find(|d| d.id == rig.dest.id)
                .unwrap();
            let orig_kit = dest_mut.recovery_kit.clone();
            dest_mut.set_active_recovery_kit(
                ActiveRecoveryKit {
                    key_id: KeyId::parse(current_id).expect("key id"),
                    created: None,
                    owner: None,
                },
                None,
            );
            save_config(&rig.daemon.config_path, &cfg).expect("save cfg");
            let rig_kit_eq = spawn_test_daemon(
                root,
                TestDaemonOpts::on_request(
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
            rig_kit_eq.stop();

            let mut cfg = load_config(&rig.daemon.config_path).expect("cfg");
            cfg.destinations
                .iter_mut()
                .find(|d| d.id == rig.dest.id)
                .unwrap()
                .recovery_kit = orig_kit;
            save_config(&rig.daemon.config_path, &cfg).expect("save cfg");

            verify_runtime_dir_and_stored_wrong(&rig);
            rig.daemon.stop();

            verify_cmdline_flow_and_history_no_secret(root, &variant);
        },
    );
}

fn verify_runtime_dir_and_stored_wrong(rig: &Rig) {
    let store = isolated_secret_store();
    let wrong_stored = strong_password();
    store
        .set_secret(
            &rig.dest.id,
            &SecretKind::Repo,
            &SecretValue::from_str_secret(&wrong_stored),
        )
        .expect("corrupt stored password");
    let err = rig
        .daemon
        .client
        .change_repository_password(rig.id(), &strong_password())
        .expect_err("wrong");
    assert_eq!(key_flow_code(&err), "stored_password_wrong");
    store
        .set_secret(
            &rig.dest.id,
            &SecretKind::Repo,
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

fn verify_cmdline_flow_and_history_no_secret(root: &Path, variant: &ResticVariant) {
    let work = root.join("hygiene");
    fs::create_dir_all(&work).expect("work");
    let cmdlines = work.join("cmdlines.log");
    let flow_snap = work.join("flow-snap.log");
    let wrapper = work.join("hygiene-restic");
    write_executable(
        &wrapper,
        &format!(
            "#!/bin/sh\ntr '\\0' ' ' < /proc/$$/cmdline >> {cmd}\nprintf '\\n' >> {cmd}\n\
             if [ -d \"$XDG_RUNTIME_DIR/kestic/key-flows\" ]; then\n\
             \x20 cat \"$XDG_RUNTIME_DIR\"/kestic/key-flows/key-flow-*.json >> {fl} 2>/dev/null || true\n\
             \x20 printf '\\n' >> {fl}\nfi\nexec {bin} \"$@\"\n",
            cmd = quote_shell(&cmdlines.to_string_lossy()),
            fl = quote_shell(&flow_snap.to_string_lossy()),
            bin = quote_shell(&variant.bin.to_string_lossy()),
        ),
    );
    let daemon = spawn_test_daemon(
        root,
        TestDaemonOpts::on_request("hygiene", "net.daester.KesticM7S386Hyg", &wrapper),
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
    assert!(!cmd_text.is_empty() && !flow_text.trim().is_empty());
    let history_bytes = fs::read(daemon.state_dir.join("history.db")).unwrap_or_default();
    let history_text = String::from_utf8_lossy(&history_bytes);
    for secret in [&old_pw, &new_pw] {
        assert_no_secret(&cmd_text, secret, "/proc/<pid>/cmdline");
        assert_no_secret(&flow_text, secret, "mid-flow key-flow-*.json");
        assert_no_secret(&history_text, secret, "history.db");
    }
    daemon.stop();
}

/// AC-M7-386-3 (a)-(c): refuses `read_only = true` (`ReadOnlyDestination`) and
/// `password_via_env = true` (`KeyFlowFailed(password_via_env)`); toggling `password_via_env`
/// back via `UpdateDestinationPassword` re-enables `ChangeRepositoryPassword`.
#[test]
fn ac_m7_386_3_refuses_read_only_and_password_via_env() {
    run_isolated_test(
        "ac_m7_386_3_refuses_read_only_and_password_via_env",
        "KESTIC_M7_386_3_INNER",
        |root| {
            let variant = latest_variant();
            let sub = variant.sub("ro-env");
            let bus = variant.bus_name("M7S386RoEnv");
            let rig = Rig::start(root, &sub, &bus, &variant.bin, false);

            let edge_repo = rig.work.join("edge-repo");
            let edge_pw = format!(" {} ", strong_password());
            let normal_pw = strong_password();
            copy_template_repo_with_passwords(&variant.bin, &edge_repo, &edge_pw, Some(&normal_pw));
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
            let store = isolated_secret_store();
            let edge_keys_before =
                sorted_key_ids_env(&variant.bin, &edge_repo, &rig.work.join("cache"), &edge_pw);
            let edge_secret_before = store
                .get_secret(
                    &DestinationId::parse(&edge_id).expect("id"),
                    &SecretKind::Repo,
                )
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
                "(b) password_via_env refused"
            );
            assert_eq!(rig.calls().len(), calls_before, "(b) refused before restic");
            assert_eq!(
                sorted_key_ids_env(&variant.bin, &edge_repo, &rig.work.join("cache"), &edge_pw),
                edge_keys_before,
                "(c) edge keys unchanged"
            );
            assert_eq!(
                store
                    .get_secret(
                        &DestinationId::parse(&edge_id).expect("id"),
                        &SecretKind::Repo,
                    )
                    .expect("get")
                    .expect("stored")
                    .as_bytes(),
                edge_secret_before.as_slice(),
                "(c) edge SecretStore unchanged"
            );

            rig.daemon
                .client
                .update_destination_password(&edge_id, &normal_pw)
                .expect("switch to normal password");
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
                "new password opens edge repo"
            );

            let ro_keys_before = sorted_key_ids_env(
                &variant.bin,
                &rig.repo,
                &rig.work.join("cache"),
                &rig.password,
            );
            let ro_secret_before = store
                .get_secret(&rig.dest.id, &SecretKind::Repo)
                .expect("get")
                .expect("stored")
                .as_bytes()
                .to_vec();
            for (also_env, bus_suffix) in [(false, "M7S386Ro1"), (true, "M7S386RoEnv2")] {
                let mut cfg = load_config(&rig.daemon.config_path).expect("cfg");
                let target = cfg
                    .destinations
                    .iter_mut()
                    .find(|d| d.id == rig.dest.id)
                    .unwrap();
                target.read_only = true;
                target.password_via_env = also_env;
                save_config(&rig.daemon.config_path, &cfg).expect("save ro");
                let ro_daemon = spawn_test_daemon(
                    root,
                    TestDaemonOpts::on_request(
                        &sub,
                        &variant.bus_name(bus_suffix),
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
                    "(a) refused before restic"
                );
                assert_eq!(
                    sorted_key_ids_env(
                        &variant.bin,
                        &rig.repo,
                        &rig.work.join("cache"),
                        &rig.password
                    ),
                    ro_keys_before
                );
                assert_eq!(
                    store
                        .get_secret(&rig.dest.id, &SecretKind::Repo)
                        .expect("get")
                        .expect("stored")
                        .as_bytes(),
                    ro_secret_before.as_slice()
                );
                ro_daemon.stop();
            }
            rig.daemon.stop();
        },
    );
}

/// AC-M7-386-4 (a)-(c) over D-Bus: failures at `key add`, `prove`, and locked Secret Service
/// never remove the old key and keep old access.
#[test]
fn ac_m7_386_4_dbus_failures_keep_old_key_and_secret_intact() {
    run_isolated_test(
        "ac_m7_386_4_dbus_failures_keep_old_key_and_secret_intact",
        "KESTIC_M7_386_4_INNER",
        |root| {
            let variant = latest_variant();
            let sub = variant.sub("fail");
            let bus = variant.bus_name("M7S386Fail");
            let rig = Rig::start(root, &sub, &bus, &variant.bin, false);
            let old_id = rig.keys(&rig.password).current().id.to_string();

            rig.fail("fail-add");
            let err = rig
                .daemon
                .client
                .change_repository_password(rig.id(), &strong_password())
                .expect_err("add fails");
            assert_eq!(key_flow_code(&err), "not_added", "(a) not_added");
            assert_eq!(rig.opens(&rig.password), Some(0), "(a) old valid");
            rig.heal("fail-add");

            rig.fail("fail-proof");
            let err = rig
                .daemon
                .client
                .change_repository_password(rig.id(), &strong_password())
                .expect_err("prove fails");
            assert_eq!(key_flow_code(&err), "unverifiable", "(b) proof failure");
            assert_eq!(rig.opens(&rig.password), Some(0), "(b) old valid");
            assert!(
                rig.keys(&rig.password).get(&old_id).is_some(),
                "(b) old key present"
            );
            assert_eq!(rig.keys(&rig.password).entries().len(), 1);

            rig.fail("fail-remove");
            let err = rig
                .daemon
                .client
                .change_repository_password(rig.id(), &strong_password())
                .expect_err("prove + withdraw fail");
            assert_eq!(key_flow_code(&err), "unverifiable", "(b2) proof failure");
            let unwithdrawn = rig
                .saved()
                .daily_key_pending_removal
                .expect("(b2) unwithdrawn key recorded");
            assert_ne!(unwithdrawn.key_id.as_str(), old_id);
            assert_eq!(rig.opens(&rig.password), Some(0), "(b2) old valid");
            rig.heal("fail-proof");
            rig.heal("fail-remove");
            rig.daemon
                .client
                .remove_key(rig.id(), unwithdrawn.key_id.as_str())
                .expect("(b2) clean up unwithdrawn key");
            assert_eq!(rig.keys(&rig.password).entries().len(), 1);

            let store: Arc<dyn SecretStore + Send + Sync> =
                Arc::new(LockableSecretStore::new(true));
            let locked_daemon = spawn_test_daemon(
                root,
                TestDaemonOpts {
                    secret_store: Some(store),
                    ..TestDaemonOpts::on_request(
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
                "(c1) SecretStoreLocked"
            );
            assert_eq!(rig.opens(&rig.password), Some(0), "(c1) old valid");
            locked_daemon.stop();

            verify_mid_flow_lock_and_post_store_refusal(root, &variant, &rig, &sub, &old_id);
            rig.daemon.stop();
        },
    );
}

fn verify_mid_flow_lock_and_post_store_refusal(
    root: &Path,
    variant: &ResticVariant,
    rig: &Rig,
    sub: &str,
    old_id: &str,
) {
    let lock_set_only: Arc<dyn SecretStore + Send + Sync> = Arc::new(LockOnSetStore::new(false));
    let d_withdraw = spawn_test_daemon(
        root,
        TestDaemonOpts {
            secret_store: Some(lock_set_only),
            ..TestDaemonOpts::on_request(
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
        ServiceErrorCode::SecretStoreLocked
    );
    assert_eq!(rig.keys(&rig.password).entries().len(), 1);
    d_withdraw.stop();

    rig.fail("fail-remove");
    let lock_both: Arc<dyn SecretStore + Send + Sync> = Arc::new(LockOnSetStore::new(true));
    let d_record = spawn_test_daemon(
        root,
        TestDaemonOpts {
            secret_store: Some(lock_both),
            ..TestDaemonOpts::on_request(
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
        ServiceErrorCode::SecretStoreLocked
    );
    rig.heal("fail-remove");
    let recorded = rig
        .saved()
        .daily_key_pending_removal
        .expect("(c3) unwithdrawn new key recorded");
    assert_ne!(recorded.key_id.as_str(), old_id);
    assert_eq!(rig.opens(&rig.password), Some(0), "(c3) old valid");
    d_record.stop();

    let d_clean = spawn_test_daemon(
        root,
        TestDaemonOpts::on_request(
            sub,
            &variant.bus_name("M7S386LockClean"),
            &rig.work.join("logging-restic"),
        ),
    );
    d_clean
        .client
        .remove_key(rig.id(), recorded.key_id.as_str())
        .expect("(c3) remove recorded unwithdrawn key");
    assert_eq!(rig.keys(&rig.password).entries().len(), 1);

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
    assert_eq!(key_flow_code(&err), "staying_key_lost");
    assert_eq!(rig.opens(&new_pw), Some(0));
    assert_eq!(
        rig.saved()
            .daily_key_pending_removal
            .as_ref()
            .map(|p| p.key_id.as_str()),
        Some(old_id)
    );
    let _ = fs::remove_file(&pw_file);
    d_clean.stop();
}

/// AC-M7-386-5 (a)-(d) against real restic **0.18.0 and latest** + `rest-server --append-only`:
/// `key remove` HTTP 403 keeps new password active and records `daily_key_pending_removal`.
#[test]
fn ac_m7_386_5_append_only_remove_failure_and_cleanup_via_remove_key() {
    run_isolated_test(
        "ac_m7_386_5_append_only_remove_failure_and_cleanup_via_remove_key",
        "KESTIC_M7_386_5_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::KeyList) {
                let label = variant.label;
                let ao_sub = variant.sub("ao");
                let ao_work = root.join(&ao_sub);
                let ao_data = ao_work.join("rest-data");
                let old_pw = strong_password();
                let new_pw = strong_password();
                let tpl = copy_template_repo_with_passwords(&variant.bin, &ao_data, &old_pw, None);
                let old_id = KeyId::parse(&tpl.daily_key_id).expect("old key id");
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
                    cmd.stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null()),
                    "rest-server-ao",
                );
                let _s = wait_listening(
                    Some(&mut server),
                    port,
                    Duration::from_secs(5),
                    "rest-server-ao",
                    String::new,
                );
                let daemon = spawn_test_daemon(
                    root,
                    TestDaemonOpts::on_request(
                        &ao_sub,
                        &variant.bus_name("M7S386Ao"),
                        &variant.bin,
                    ),
                );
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
                    .add_destination(&dest, "connect", &old_pw, &BackendSecrets::default())
                    .expect("connect append-only rest dest");

                let err = daemon
                    .client
                    .change_repository_password(&dest_id, &new_pw)
                    .expect_err("append-only must fail on key remove");
                assert_eq!(key_flow_code(&err), "old_daily_key_kept", "{label}");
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
                    Some(old_id.as_str())
                );
                assert_eq!(saved.pending_kit_removal(), None);
                assert!(
                    Command::new(&variant.bin)
                        .args(["-r", &format!("rest:{rest_url}"), "snapshots", "--json"])
                        .env("RESTIC_PASSWORD", &new_pw)
                        .env("RESTIC_CACHE_DIR", ao_work.join("cache"))
                        .status()
                        .expect("snapshots")
                        .success()
                );
                let err = daemon
                    .client
                    .change_repository_password(&dest_id, &strong_password())
                    .expect_err("repeat change while pending must fail");
                assert_eq!(key_flow_code(&err), "old_daily_key_pending");
                daemon.stop();
                drop(server);
            }
        },
    );
}

/// AC-M7-386-5 (a)-(d) D-Bus smoke: `old_daily_key_kept` rewrites `kestic-meta`, `RemoveKey`
/// refuses kit/foreign IDs, removes the pending old daily key cleanly, and preserves parallel
/// `recovery_kit_pending_removal`.
#[test]
fn ac_m7_386_5_local_cleanup_deadlock_freedom_and_parallel_kit() {
    run_isolated_test(
        "ac_m7_386_5_local_cleanup_deadlock_freedom_and_parallel_kit",
        "KESTIC_M7_386_5B_INNER",
        |root| {
            let variant = latest_variant();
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
            let old_id = rig.keys(&rig.password).current().id.to_string();

            let src = rig.work.join("src");
            fs::create_dir_all(&src).expect("src");
            fs::write(src.join("f.txt"), "data").expect("file");
            let backup =
                Backup::new("Docs", Source::folder(&src), rig.dest.id.clone()).expect("backup");
            let backup_id = rig.daemon.client.add_backup(&backup).expect("add backup");
            wait_meta_daily_key(
                &variant.bin,
                &rig.work,
                &rig.repo,
                &rig.password,
                &backup_id,
                &old_id,
            );
            wait_daemon_idle(&rig.daemon.client, "initial metadata snapshot settled");

            // Also create a pending kit removal to verify parallel preservation.
            let kit_pw2 = strong_password();
            rig.fail("fail-remove");
            let kit_err = rig
                .daemon
                .client
                .activate_recovery_kit(rig.id(), &kit_pw2, true, &kit_id)
                .expect_err("kit renewal keeps kit_id pending");
            assert_eq!(key_flow_code(&kit_err), "old_kit_kept");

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
            let new_id = rig.keys(&pw2).current().id.to_string();
            wait_meta_daily_key(
                &variant.bin,
                &rig.work,
                &rig.repo,
                &pw2,
                &backup_id,
                &new_id,
            );
            wait_daemon_idle(&rig.daemon.client, "post-change metadata snapshot settled");
            rig.heal("fail-remove");

            let err = rig
                .daemon
                .client
                .remove_key(
                    rig.id(),
                    rig.saved().recovery_kit_key().expect("active kit"),
                )
                .expect_err("RemoveKey must refuse active kit ID");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidInput");
            let err = rig
                .daemon
                .client
                .remove_key(rig.id(), &"ab".repeat(32))
                .expect_err("RemoveKey must refuse foreign ID");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.InvalidInput");

            rig.daemon
                .client
                .remove_key(rig.id(), &old_id)
                .expect("RemoveKey removes pending old daily key");
            assert_eq!(rig.saved().daily_key_pending_removal, None);
            assert_eq!(
                rig.saved().pending_kit_removal().map(|p| p.key_id.as_str()),
                Some(kit_id.as_str()),
                "(d) parallel recovery_kit_pending_removal preserved"
            );
            assert!(
                rig.keys(&pw2).get(&kit_id).is_some(),
                "(d) parallel pending kit key still in repo"
            );
            assert_eq!(rig.opens(&rig.password), Some(12), "(d) old gone");
            assert_eq!(rig.opens(&pw2), Some(0), "(d) new works");
            rig.daemon.stop();
        },
    );
}

fn write_gate_restic(gate_dir: &Path, bin: &Path) -> PathBuf {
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
             \x20 *\" backup \"*) [ -f {g}/arm-backup ] && hit {g}/in-backup {g}/rel-backup ;;\n\
             \x20 *\" key add \"*) [ -f {g}/arm-key ] && hit {g}/in-key {g}/rel-key ;;\n\
             esac\n\
             exec {bin} \"$@\"\n",
            g = quote_shell(&gate_dir.to_string_lossy()),
            bin = quote_shell(&bin.to_string_lossy()),
        ),
    );
    script
}

/// AC-M7-386-6 (a)-(b) + Row 10 restart recovery: thin D-Bus claim smoke verifying rejection of
/// `ChangeRepositoryPassword` during Backup (`AlreadyRunning`), rejection of concurrent mutations
/// + `StartAllBackups` skip + `StartRestore` queuing during `ChangeRepositoryPassword`, and
///   restart cleanup of orphaned `pw-*` files.
#[test]
fn ac_m7_386_6_destination_claims_exclusivity_and_restart_recovery() {
    run_isolated_test(
        "ac_m7_386_6_destination_claims_exclusivity_and_restart_recovery",
        "KESTIC_M7_386_6_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("excl");
            fs::create_dir_all(&work).expect("work");
            let gate_restic = write_gate_restic(&work, &variant.bin);

            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts::on_request("excl", "net.daester.KesticM7S386Excl", &gate_restic),
            );
            let repo = work.join("repo");
            let (dest, _) =
                add_local_destination(&daemon.client, &variant.bin, &repo, "Excl", |_| {});
            let src = work.join("src");
            fs::create_dir_all(&src).expect("src");
            fs::write(src.join("x.txt"), "data").expect("file");
            let backup =
                Backup::new("Docs", Source::folder(&src), dest.id.clone()).expect("backup");
            let backup_id = daemon.client.add_backup(&backup).expect("add backup");

            // (a) Backup active -> ChangeRepositoryPassword rejected with AlreadyRunning.
            fs::write(work.join("arm-backup"), b"").expect("arm backup");
            let run_id = daemon
                .client
                .start_backup(&backup_id)
                .expect("start backup");
            wait_until_within(Duration::from_secs(15), "entered backup gate", || {
                work.join("in-backup").exists()
            });
            let err = daemon
                .client
                .change_repository_password(dest.id.as_str(), &strong_password())
                .expect_err("ChangeRepositoryPassword during backup must fail");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.AlreadyRunning");
            fs::write(work.join("rel-backup"), b"").expect("release backup");
            wait_backup_ok(&daemon, &run_id);
            let snap_id = daemon
                .client
                .list_backup_snapshots(&backup_id)
                .expect("snaps")
                .current_snapshots
                .into_iter()
                .next()
                .expect("snap")
                .id;

            // (b) ChangeRepositoryPassword active -> concurrent ops rejected, StartAllBackups skips,
            // StartRestore queues as Pending and runs to Ok afterwards.
            fs::write(work.join("arm-key"), b"").expect("arm key");
            let client_bg = daemon.client.clone();
            let dest_id = dest.id.as_str().to_owned();
            let new_pw = strong_password();
            let new_pw_check = new_pw.clone();
            let handle =
                std::thread::spawn(move || client_bg.change_repository_password(&dest_id, &new_pw));
            wait_until_within(Duration::from_secs(10), "entered key add gate", || {
                work.join("in-key").exists()
            });

            let err = daemon
                .client
                .start_backup(&backup_id)
                .expect_err("StartBackup during ChangeRepositoryPassword");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.AlreadyRunning");
            let err = daemon
                .client
                .remove_destination(dest.id.as_str())
                .expect_err("RemoveDestination during ChangeRepositoryPassword");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.AlreadyRunning");
            let all = daemon.client.start_all_backups().expect("start all");
            assert!(all.skipped.iter().any(|s| s.backup_id == backup_id));
            let restore_dir = work.join("restore");
            fs::create_dir_all(&restore_dir).expect("mkdir");
            let queued_restore_id = daemon
                .client
                .start_restore(&RestoreRequest {
                    destination_id: dest.id.as_str().to_owned(),
                    snapshot_id: snap_id,
                    selection: vec![],
                    target: RestoreTarget::NewFolder {
                        dir: restore_dir.to_string_lossy().into_owned(),
                    },
                    overwrite: RestoreOverwrite::Always,
                    preview_id: None,
                })
                .expect("StartRestore queues during ChangeRepositoryPassword");
            assert_eq!(
                daemon
                    .client
                    .get_run_detail(&queued_restore_id)
                    .expect("detail")
                    .run
                    .status(),
                RunStatus::Pending
            );

            fs::write(work.join("rel-key"), b"").expect("release key");
            handle
                .join()
                .expect("join")
                .expect("ChangeRepositoryPassword finishes");
            wait_backup_ok(&daemon, &queued_restore_id);
            assert_eq!(
                Command::new(&variant.bin)
                    .args([
                        "-r",
                        repo.to_str().unwrap(),
                        "snapshots",
                        "--json",
                        "--no-lock"
                    ])
                    .env("RESTIC_PASSWORD", &new_pw_check)
                    .env("RESTIC_CACHE_DIR", work.join("cache"))
                    .status()
                    .expect("snapshots")
                    .code(),
                Some(0)
            );

            verify_restart_orphan_cleanup(root, &dest, &variant.bin, daemon);
        },
    );
}

fn verify_restart_orphan_cleanup(root: &Path, dest: &Destination, bin: &Path, daemon: TestDaemon) {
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
    daemon.stop();

    let restarted = spawn_test_daemon(
        root,
        TestDaemonOpts::on_request("excl", "net.daester.KesticM7S386Restart", bin),
    );
    assert!(!orphan_pw.exists(), "Row 10: orphaned pw-* file cleaned");
    assert!(restarted.client.get_state().is_ok());
    restarted.stop();
}
