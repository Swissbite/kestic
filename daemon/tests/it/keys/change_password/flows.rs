// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! `AC-M7-386-1`, `AC-M7-386-2`, and `AC-M7-386-3` D-Bus integration tests.

use super::super::{repo_keys, stored_repo_password, wait_daemon_idle, write_meta_snapshot_raw};
use super::{
    Rig, common, sorted_key_ids_env, wait_backup_ok, wait_meta_daily_key, wait_no_active_runs,
};
use common::VersionDependent;
use common::daemon_rig::{TestDaemonOpts, spawn_test_daemon};
use common::fixtures::add_local_destination;
use common::isolation::{
    ResticVariant, isolated_secret_store, latest_variant, restic_variants_all, run_isolated_test,
};
use common::restic_spy::key_flow_code;
use common::state_wait::assert_dbus_error_name;
use kestic_core::config::save_config;
use kestic_core::keys::list::KeyId;
use kestic_core::meta_snapshot::{MetaDocument, MetaKeys};
use kestic_core::model::{
    ActiveRecoveryKit, Backup, Destination, DestinationId, DestinationKind, RunKind, RunStatus,
    Source,
};
use kestic_core::restic::quote_shell;
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_daemon::dbus_api::BackendSecrets;
use kestic_test_support::config::load_config;
use kestic_test_support::password::{assert_no_secret, strong_password};
use kestic_test_support::repo_template::{add_test_key, copy_template_repo_with_passwords};
use kestic_test_support::tools::write_executable;
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

fn assert_happy_path_call_order(calls: &[String], old_id: &str, new_id: &str, label: &str) {
    let idx_add = calls
        .iter()
        .position(|c| c.contains("key add") && c.contains("--new-password-file"))
        .expect("key add --new-password-file logged");
    let idx_snaps = calls
        .iter()
        .position(|c| {
            c.contains("snapshots")
                && c.contains("--no-lock")
                && c.contains("--latest 1")
                && c.contains(&format!("--key-hint {new_id}"))
        })
        .expect("snapshots --no-lock --latest 1 --key-hint <new_id> logged");
    let idx_list = calls[idx_snaps + 1..]
        .iter()
        .position(|c| {
            c.contains("key list")
                && c.contains("--json")
                && c.contains("--no-lock")
                && c.contains(&format!("--key-hint {new_id}"))
        })
        .map(|i| idx_snaps + 1 + i)
        .expect("key list --json --no-lock --key-hint <new_id> logged after snapshots");
    let idx_remove = calls
        .iter()
        .position(|c| {
            c.contains(&format!("key remove {old_id}"))
                && c.contains(&format!("--key-hint {new_id}"))
        })
        .expect("key remove <old_id> --key-hint <new_id> logged");
    assert!(
        idx_add < idx_snaps && idx_snaps < idx_list && idx_list < idx_remove,
        "{label}: expected key add < snapshots < key list < key remove, got {idx_add}/{idx_snaps}/{idx_list}/{idx_remove}"
    );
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

                let calls_before = rig.calls().len();
                rig.daemon
                    .client
                    .change_repository_password(rig.id(), &new_pw)
                    .expect("(a)-(d) ChangeRepositoryPassword");

                let new_id = rig.keys(&new_pw).current().id.to_string();
                assert_ne!(new_id, old_id, "{label}: (a) new_id != old_id");
                assert_happy_path_call_order(&rig.calls()[calls_before..], &old_id, &new_id, label);
                assert_eq!(
                    stored_repo_password(rig.id()).as_deref(),
                    Some(new_pw.as_str()),
                    "{label}: (c) SecretStore holds new password verbatim"
                );
                let rt_flow_path = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").expect("rt"))
                    .join("kestic/key-flows")
                    .join(format!("key-flow-{}.json", rig.id()));
                assert!(
                    !rt_flow_path.exists(),
                    "{label}: key-flow record removed after completion"
                );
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

/// AC-M7-386-1 against real restic **0.18.0 and latest**: `ChangeRepositoryPassword` succeeds
/// for destinations without a recovery kit and when a recorded kit was externally deleted.
#[test]
fn ac_m7_386_1_no_kit_and_externally_deleted_kit() {
    run_isolated_test(
        "ac_m7_386_1_no_kit_and_externally_deleted_kit",
        "KESTIC_M7_386_1_NOKIT_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::KeyList) {
                let label = variant.label;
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
                assert_eq!(
                    nokit.opens(&nokit_new),
                    Some(0),
                    "{label}: no-kit new opens"
                );
                assert_eq!(
                    nokit.opens(&nokit.password),
                    Some(12),
                    "{label}: no-kit old Exit 12"
                );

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
                assert_eq!(
                    nokit.opens(&delkit_new),
                    Some(0),
                    "{label}: deleted-kit new opens"
                );
                assert_eq!(
                    nokit.opens(&nokit_new),
                    Some(12),
                    "{label}: deleted-kit previous daily Exit 12"
                );
                assert!(
                    nokit.keys(&delkit_new).get(&delkit_id).is_none(),
                    "{label}: deleted kit remains absent"
                );
                nokit.daemon.stop();
            }
        },
    );
}

/// AC-M7-386-1 against real restic **0.18.0 and latest**: `ChangeRepositoryPassword` invalidates
/// an active `OldDailyKeyOffer` and clears prior `meta.retry_gates` so the scheduler rewrites
/// `kestic-meta` without another backup.
#[test]
fn ac_m7_386_1_offer_invalidation_and_retry_gate_meta() {
    run_isolated_test(
        "ac_m7_386_1_offer_invalidation_and_retry_gate_meta",
        "KESTIC_M7_386_1_OFFER_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::KeyList) {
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
                let kit_id = KeyId::parse(tpl.kit_key_id.as_deref().expect("kit key id"))
                    .expect("kit key id");
                let src_dir = work.join("meta-src");
                fs::create_dir_all(&src_dir).expect("meta-src");
                fs::write(src_dir.join("a.txt"), "hello").expect("file");
                let src_dest =
                    Destination::new("Src", DestinationKind::Local { path: repo.clone() })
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
                        ..TestDaemonOpts::on_request(
                            &sub,
                            &variant.bus_name("M7S386Offer"),
                            &wrapper,
                        )
                    },
                );
                let dest =
                    Destination::new("Connected", DestinationKind::Local { path: repo.clone() })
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
                            matches!(r.kind(), RunKind::Meta { .. })
                                && r.status() == RunStatus::Error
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
                    .remove_old_daily_key(
                        &connected.destination_id,
                        &old_daily_key.id,
                        &offer_token,
                    )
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
            }
        },
    );
}

fn verify_invalid_and_in_use_passwords(rig: &Rig) {
    let calls_before = rig.calls().len();
    let keys_before = rig.sorted_key_ids(&rig.password);
    let secret_before = stored_repo_password(rig.id());

    let sample = strong_password();
    for bad in [
        String::new(),
        format!(" {sample}"),
        format!("{sample} "),
        format!("\u{feff}{sample}"),
        format!("\u{85}{sample}"),
        format!("{sample}\u{3000}"),
        format!("{sample}\nmore"),
        format!("{sample}\rmore"),
        format!("{sample}\tmore"),
        format!("{sample}\x7fmore"),
        "a".repeat(1025),
        "ä".repeat(513),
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
    assert_eq!(rig.calls().len(), calls_before, "(a) no restic call");
    assert_eq!(
        rig.sorted_key_ids(&rig.password),
        keys_before,
        "(a) keys unchanged"
    );
    assert_eq!(
        stored_repo_password(rig.id()),
        secret_before,
        "(a) SecretStore unchanged"
    );

    let kit_pw = strong_password();
    rig.daemon
        .client
        .activate_recovery_kit(rig.id(), &kit_pw, true, "")
        .expect("kit");
    let foreign_pw = strong_password();
    add_test_key(&rig.repo, &rig.password, &foreign_pw, Some("foreign-pc"));
    let keys_with_all = rig.sorted_key_ids(&rig.password);
    let adds_before = rig.calls().iter().filter(|c| c.contains("key add")).count();
    for existing in [&rig.password, &kit_pw, &foreign_pw] {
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
        adds_before,
        "(b) no key add for password_in_use"
    );
    assert_eq!(
        rig.sorted_key_ids(&rig.password),
        keys_with_all,
        "(b) keys unchanged"
    );
    assert_eq!(
        stored_repo_password(rig.id()),
        secret_before,
        "(b) SecretStore unchanged"
    );
}

/// AC-M7-386-2 (a)-(d): invalid passwords, `password_in_use`, `removal_refused`,
/// `stored_password_wrong`, `runtime_dir_unusable` (fail closed), and secret hygiene across D-Bus
/// errors, `/proc/<pid>/cmdline`, `key-flow-*.json`, `config.toml`, and `history.db`.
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
            verify_invalid_and_in_use_passwords(&rig);

            // (c) Current key == `recovery_kit_key_id` -> `removal_refused` before `key add`.
            let keys_before_refused = rig.sorted_key_ids(&rig.password);
            let secret_before_refused = stored_repo_password(rig.id());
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
            let adds_before_refused = rig.calls().iter().filter(|c| c.contains("key add")).count();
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
            assert_eq!(
                rig.calls().iter().filter(|c| c.contains("key add")).count(),
                adds_before_refused,
                "(c) removal_refused runs no key add"
            );
            assert_eq!(
                rig.sorted_key_ids(&rig.password),
                keys_before_refused,
                "(c) keys unchanged after removal_refused"
            );
            assert_eq!(
                stored_repo_password(rig.id()),
                secret_before_refused,
                "(c) SecretStore unchanged after removal_refused"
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
    let keys_before_wrong = rig.sorted_key_ids(&rig.password);
    store
        .set_secret(
            &rig.dest.id,
            &SecretKind::Repo,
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
    assert_eq!(
        rig.sorted_key_ids(&rig.password),
        keys_before_wrong,
        "(c) keys unchanged after stored_password_wrong"
    );
    assert_eq!(
        stored_repo_password(rig.id()).as_deref(),
        Some(wrong_stored.as_str()),
        "(c) SecretStore unchanged after stored_password_wrong"
    );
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

    let pw_rt = kestic_rt.join("pw");
    let pw_bak = kestic_rt.join("pw-bak");
    if pw_rt.exists() {
        fs::rename(&pw_rt, &pw_bak).expect("rename pw rt");
    }
    let pw_target = rt_base.join("pw-sym-target");
    fs::create_dir_all(&pw_target).expect("mkdir pw target");
    symlink(&pw_target, &pw_rt).expect("symlink pw");
    let err = rig
        .daemon
        .client
        .change_repository_password(rig.id(), &strong_password())
        .expect_err("symlinked kestic/pw dir must fail closed");
    fs::remove_file(&pw_rt).expect("rm pw symlink");
    if pw_bak.exists() {
        fs::rename(&pw_bak, &pw_rt).expect("restore pw rt");
    }
    assert_eq!(
        key_flow_code(&err),
        "runtime_dir_unusable",
        "(d) symlinked XDG_RUNTIME_DIR/kestic/pw fails closed"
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
    let cfg_text = fs::read_to_string(&daemon.config_path).expect("config.toml");
    assert!(!cmd_text.is_empty() && !flow_text.trim().is_empty());
    let history_bytes = fs::read(daemon.state_dir.join("history.db")).unwrap_or_default();
    let history_text = String::from_utf8_lossy(&history_bytes);
    for secret in [&old_pw, &new_pw] {
        assert_no_secret(&cmd_text, secret, "/proc/<pid>/cmdline");
        assert_no_secret(&flow_text, secret, "mid-flow key-flow-*.json");
        assert_no_secret(&cfg_text, secret, "config.toml");
        assert_no_secret(&history_text, secret, "history.db");
    }
    daemon.stop();
}

/// AC-M7-386-3 (a)-(c) against real restic **0.18.0 and latest**: refuses `read_only = true`
/// (`ReadOnlyDestination`) and `password_via_env = true` (`KeyFlowFailed(password_via_env)`);
/// toggling `password_via_env` back via `UpdateDestinationPassword` re-enables
/// `ChangeRepositoryPassword`.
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

                let edge_repo = rig.work.join("edge-repo");
                let edge_pw = format!(" {} ", strong_password());
                let normal_pw = strong_password();
                copy_template_repo_with_passwords(
                    &variant.bin,
                    &edge_repo,
                    &edge_pw,
                    Some(&normal_pw),
                );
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
                    .get_secret(&edge_saved.id, &SecretKind::Repo)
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
                assert_eq!(
                    sorted_key_ids_env(&variant.bin, &edge_repo, &rig.work.join("cache"), &edge_pw),
                    edge_keys_before,
                    "{label}: (c) edge keys unchanged"
                );
                assert_eq!(
                    store
                        .get_secret(&edge_saved.id, &SecretKind::Repo)
                        .expect("get")
                        .expect("stored")
                        .as_bytes(),
                    edge_secret_before.as_slice(),
                    "{label}: (c) edge SecretStore unchanged"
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
                    "{label}: new password opens edge repo"
                );

                verify_read_only_refusals(root, &variant, &sub, &rig);
                rig.daemon.stop();
            }
        },
    );
}

fn verify_read_only_refusals(root: &Path, variant: &ResticVariant, sub: &str, rig: &Rig) {
    let label = variant.label;
    let store = isolated_secret_store();
    let ro_keys_before = rig.sorted_key_ids(&rig.password);
    let ro_secret_before = store
        .get_secret(&rig.dest.id, &SecretKind::Repo)
        .expect("get")
        .expect("stored")
        .as_bytes()
        .to_vec();
    for (ro_case, also_env, bus_suffix) in [
        ("read_only_only", false, "M7S386Ro1"),
        ("read_only_and_env", true, "M7S386RoEnv2"),
    ] {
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
                sub,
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
            "{label}/{ro_case}: (a) refused before restic"
        );
        assert_eq!(
            rig.sorted_key_ids(&rig.password),
            ro_keys_before,
            "{label}/{ro_case}: (c) keys unchanged"
        );
        assert_eq!(
            store
                .get_secret(&rig.dest.id, &SecretKind::Repo)
                .expect("get")
                .expect("stored")
                .as_bytes(),
            ro_secret_before.as_slice(),
            "{label}/{ro_case}: (c) SecretStore unchanged"
        );
        ro_daemon.stop();
    }
}

/// AC-M19-844-2 (a)–(c): after the repository password was changed on another computer,
/// `UpdateDestinationPassword` verifies and saves the new password, clears `password_rejected`,
/// allows the next backup to succeed, and leaves repository keys unchanged.
#[test]
fn ac_m19_844_2_update_saved_password_after_remote_change() {
    run_isolated_test(
        "ac_m19_844_2_update_saved_password_after_remote_change",
        "KESTIC_M19_844_2_INNER",
        |root| {
            let variant = latest_variant();
            let sub = variant.sub("m19_844_2");
            let bus = variant.bus_name("M19S844RemoteChange");
            let rig = Rig::start(root, &sub, &bus, &variant.bin, true);
            let src = rig.work.join("src");
            fs::create_dir_all(&src).expect("src dir");
            fs::write(src.join("file.txt"), "hello").expect("src file");
            let backup_id = common::fixtures::add_folder_backup(
                &rig.daemon.client,
                &src,
                &rig.dest.id,
                "Docs",
                |_| {},
            )
            .id;
            wait_daemon_idle(&rig.daemon.client, "before remote change");

            // Simulate another computer changing the repository password (add new key, remove old).
            let old_keys = repo_keys(&variant.bin, &rig.repo, &rig.password, &rig.work);
            let old_id = old_keys.current().id.as_str().to_owned();
            let new_pw = strong_password();
            add_test_key(&rig.repo, &rig.password, &new_pw, None);
            let rm_status = Command::new(&variant.bin)
                .args([
                    "-r",
                    &rig.repo.to_string_lossy(),
                    "--no-cache",
                    "key",
                    "remove",
                    &old_id,
                ])
                .env("RESTIC_PASSWORD", &new_pw)
                .env_remove("RESTIC_PASSWORD_COMMAND")
                .status()
                .expect("key remove");
            assert!(rm_status.success(), "remote key remove failed");

            // A backup run fails with WrongPassword and marks `password_rejected`.
            rig.daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("start_backup");
            wait_until_within(
                Duration::from_secs(20),
                "password_rejected after remote change",
                || {
                    rig.daemon.client.get_state().is_ok_and(|s| {
                        s.destinations
                            .iter()
                            .any(|d| d.destination.id.as_str() == rig.id() && d.password_rejected)
                    })
                },
            );

            let keys_before = rig.sorted_key_ids(&new_pw);

            // (a) A wrong password is rejected without modifying the saved password.
            let wrong_pw = format!("{new_pw}-wrong");
            let wrong_res = rig
                .daemon
                .client
                .update_destination_password(rig.id(), &wrong_pw);
            assert!(
                wrong_res.is_err(),
                "AC-M19-844-2 (a): wrong password must be rejected"
            );
            assert_eq!(
                stored_repo_password(rig.id()).as_deref(),
                Some(rig.password.as_str()),
                "AC-M19-844-2 (a): failed verification must keep previous saved password"
            );

            rig.daemon
                .client
                .update_destination_password(rig.id(), &new_pw)
                .expect("update_destination_password");

            // (a) Checked and saved in SecretStore.
            assert_eq!(
                stored_repo_password(rig.id()).as_deref(),
                Some(new_pw.as_str()),
                "AC-M19-844-2 (a): new password saved in SecretStore"
            );

            // (b) Next backup succeeds and clears `password_rejected`.
            let next_run_id = rig
                .daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("next start_backup");
            wait_backup_ok(&rig.daemon, &next_run_id);
            let status_after = rig.daemon.client.get_state().expect("state after backup");
            let dest_after = status_after
                .destinations
                .iter()
                .find(|d| d.destination.id.as_str() == rig.id())
                .expect("dest");
            assert!(
                !dest_after.password_rejected,
                "AC-M19-844-2 (b): password_rejected cleared after succeeding backup"
            );

            // (c) Keys in the repository remain unchanged.
            assert_eq!(
                rig.sorted_key_ids(&new_pw),
                keys_before,
                "AC-M19-844-2 (c): repository keys unchanged"
            );
            rig.daemon.stop();
        },
    );
}
