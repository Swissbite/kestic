// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! `AC-M7-386-4` and `AC-M7-386-5` D-Bus integration tests: failure rollback, `rest-server
//! --append-only` partial success, stale-note cleanup, deadlock freedom, and parallel pending-kit
//! protection.

use super::super::{LockOnSetStore, stored_repo_password, wait_daemon_idle};
use super::{Rig, common, wait_meta_daily_key};
use common::VersionDependent;
use common::daemon_rig::{TestDaemon, TestDaemonOpts, spawn_test_daemon};
use common::fakes::LockableSecretStore;
use common::isolation::{
    ResticVariant, restic_variants_all, restic_variants_latest, run_isolated_test,
};
use common::restic_spy::{KillOnDrop, key_flow_code, logging_restic};
use common::state_wait::assert_dbus_error_name;
use kestic_core::keys::files::{FlowKind, FlowRecord};
use kestic_core::keys::list::KeyId;
use kestic_core::model::{Backup, Destination, DestinationKind, Source};
use kestic_core::restic::quote_shell;
use kestic_core::secrets::SecretStore;
use kestic_daemon::dbus_api::{BackendSecrets, KesticDbusError};
use kestic_i18n::codes::ServiceErrorCode;
use kestic_test_support::config::load_config;
use kestic_test_support::password::strong_password;
use kestic_test_support::repo_template::copy_template_repo_with_passwords;
use kestic_test_support::tools::{free_loopback_port, rest_server_binary, wait_listening};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

fn assert_no_remove_of(calls: &[String], old_id: &str, ctx: &str) {
    assert!(
        !calls
            .iter()
            .any(|c| c.contains(&format!("key remove {old_id}"))),
        "{ctx}: must not call key remove on {old_id}"
    );
}

/// AC-M7-386-4 (a)-(d) over D-Bus against real restic **0.18.0 and latest**: failures at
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
                let old_id = rig.keys(&rig.password).current().id.to_string();

                let calls_before = rig.calls().len();
                rig.fail("fail-add");
                let err = rig
                    .daemon
                    .client
                    .change_repository_password(rig.id(), &strong_password())
                    .expect_err("add fails");
                assert_eq!(key_flow_code(&err), "not_added", "{label}: (a) not_added");
                assert_no_remove_of(&rig.calls()[calls_before..], &old_id, "(a) fail-add");
                assert_eq!(
                    rig.keys(&rig.password).entries().len(),
                    1,
                    "{label}: (a) 1 key"
                );
                assert_eq!(rig.opens(&rig.password), Some(0), "{label}: (a) old valid");
                assert_eq!(
                    stored_repo_password(rig.id()).as_deref(),
                    Some(rig.password.as_str()),
                    "{label}: (a) secret unchanged"
                );
                rig.heal("fail-add");

                let calls_before = rig.calls().len();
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
                assert_no_remove_of(&rig.calls()[calls_before..], &old_id, "(b) fail-proof");
                assert_eq!(rig.opens(&rig.password), Some(0), "{label}: (b) old valid");
                assert_eq!(
                    stored_repo_password(rig.id()).as_deref(),
                    Some(rig.password.as_str()),
                    "{label}: (b) secret unchanged"
                );
                assert!(
                    rig.keys(&rig.password).get(&old_id).is_some(),
                    "{label}: (b) old key present"
                );
                assert_eq!(rig.keys(&rig.password).entries().len(), 1);

                let calls_before = rig.calls().len();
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
                assert_no_remove_of(&rig.calls()[calls_before..], &old_id, "(b2) withdraw fail");
                let unwithdrawn = rig
                    .saved()
                    .daily_key_pending_removal
                    .expect("(b2) unwithdrawn key recorded");
                assert_ne!(unwithdrawn.key_id.as_str(), old_id);
                assert_eq!(rig.opens(&rig.password), Some(0), "{label}: (b2) old valid");
                assert_eq!(
                    stored_repo_password(rig.id()).as_deref(),
                    Some(rig.password.as_str()),
                    "{label}: (b2) secret unchanged"
                );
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
                    "{label}: (c1) SecretStoreLocked"
                );
                assert_eq!(rig.opens(&rig.password), Some(0), "{label}: (c1) old valid");
                assert_eq!(
                    rig.keys(&rig.password).entries().len(),
                    1,
                    "{label}: (c1) 1 key"
                );
                assert_eq!(
                    stored_repo_password(rig.id()).as_deref(),
                    Some(rig.password.as_str()),
                    "{label}: (c1) secret unchanged"
                );
                locked_daemon.stop();

                verify_mid_flow_lock_and_post_store_refusal(root, &variant, &rig, &sub, &old_id);
                rig.daemon.stop();
            }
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
    let label = variant.label;
    let calls_before = rig.calls().len();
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
    assert_no_remove_of(&rig.calls()[calls_before..], old_id, "(c2) LockOnSetStore");
    assert_eq!(rig.keys(&rig.password).entries().len(), 1);
    assert_eq!(
        stored_repo_password(rig.id()).as_deref(),
        Some(rig.password.as_str()),
        "{label}: (c2) secret unchanged"
    );
    d_withdraw.stop();

    let calls_before = rig.calls().len();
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
    assert_no_remove_of(&rig.calls()[calls_before..], old_id, "(c3) LockOnSetStore");
    rig.heal("fail-remove");
    let recorded = rig
        .saved()
        .daily_key_pending_removal
        .expect("(c3) unwithdrawn new key recorded");
    assert_ne!(recorded.key_id.as_str(), old_id);
    assert_eq!(rig.opens(&rig.password), Some(0), "{label}: (c3) old valid");
    assert_eq!(
        stored_repo_password(rig.id()).as_deref(),
        Some(rig.password.as_str()),
        "{label}: (c3) secret unchanged"
    );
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
        stored_repo_password(rig.id()).as_deref(),
        Some(new_pw.as_str()),
        "{label}: (d) new password preserved in SecretStore"
    );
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
/// `key remove` HTTP 403 keeps new password active, records `daily_key_pending_removal`, and
/// rejects repeated `ChangeRepositoryPassword` with `old_daily_key_pending` before `key add`.
fn verify_append_only_rest_change(root: &Path, variant: &ResticVariant) {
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
    let wrapper = logging_restic(&ao_work, &variant.bin);
    let daemon = spawn_test_daemon(
        root,
        TestDaemonOpts::on_request(&ao_sub, &variant.bus_name("M7S386Ao"), &wrapper),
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
    assert_eq!(
        stored_repo_password(&dest_id).as_deref(),
        Some(new_pw.as_str()),
        "{label}: (a) SecretStore holds new_pw"
    );
    for (pw_label, pw) in [("new", &new_pw), ("old", &old_pw)] {
        assert!(
            Command::new(&variant.bin)
                .args(["-r", &format!("rest:{rest_url}"), "snapshots", "--json"])
                .env("RESTIC_PASSWORD", pw)
                .env("RESTIC_CACHE_DIR", ao_work.join("cache"))
                .status()
                .expect("snapshots")
                .success(),
            "{label}: (a) {pw_label} password opens append-only repo"
        );
    }

    let read_calls = || {
        fs::read_to_string(ao_work.join("calls.log"))
            .unwrap_or_default()
            .lines()
            .filter(|c| c.contains("key add"))
            .count()
    };
    let adds_before = read_calls();
    let err = daemon
        .client
        .change_repository_password(&dest_id, &strong_password())
        .expect_err("repeat change while pending must fail");
    assert_eq!(
        key_flow_code(&err),
        "old_daily_key_pending",
        "{label}: (c) old_daily_key_pending"
    );
    assert_eq!(
        read_calls(),
        adds_before,
        "{label}: (c) old_daily_key_pending runs no key add"
    );
    daemon.stop();
    drop(server);
}

fn verify_local_cleanup_and_deadlock_freedom(root: &Path, variant: &ResticVariant) {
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
    let old_id = rig.keys(&rig.password).current().id.to_string();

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
    wait_daemon_idle(&rig.daemon.client, "initial metadata snapshot settled");

    // Snapshot config.toml inside `on-remove` to prove (b) persists before `key remove` executes.
    let pre_remove_cfg = rig.work.join("pre-remove-config.toml");
    let hook = rig.work.join("on-remove");
    fs::write(
        &hook,
        format!(
            "cp {cfg} {snap}\nrm -f {hook}\n",
            cfg = quote_shell(&rig.daemon.config_path.to_string_lossy()),
            snap = quote_shell(&pre_remove_cfg.to_string_lossy()),
            hook = quote_shell(&hook.to_string_lossy()),
        ),
    )
    .expect("write pre-remove hook");
    rig.fail("fail-remove");
    let pw2 = strong_password();
    let err = rig
        .daemon
        .client
        .change_repository_password(rig.id(), &pw2)
        .expect_err("injected remove failure");
    assert_eq!(key_flow_code(&err), "old_daily_key_kept");
    assert_eq!(
        load_config(&pre_remove_cfg)
            .expect("pre-remove config")
            .destination(&rig.dest.id)
            .and_then(|d| d.daily_key_pending_removal.as_ref())
            .map(|p| p.key_id.as_str()),
        Some(old_id.as_str()),
        "{label}: (b) daily_key_pending_removal persisted before key remove ran"
    );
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
    let rig_restart = spawn_test_daemon(
        root,
        TestDaemonOpts::on_request(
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
    rig.fail("fail-remove");
    let pw3 = strong_password();
    let pw2_id = rig.keys(pw2).current().id.to_string();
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

    rig.fail("fail-remove");
    let pw5 = strong_password();
    let pw4_id = rig.keys(&pw4).current().id.to_string();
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
    let pw6_id = rig.keys(&pw6).current().id.to_string();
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
    let cur_id = rig.keys(current_pw).current().id.to_string();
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
    let leftover_id = rig.keys(&leftover_pw).current().id.to_string();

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
    let pw8_id = rig.keys(&pw8).current().id.to_string();
    assert!(
        rig.restic(current_pw, &["key", "remove", &pw8_id])
            .status
            .success()
    );
}

fn verify_offer_clear_on_kept(root: &Path, variant: &ResticVariant) {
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
    let orig_id = src_off.keys(&src_off.password).current().id.to_string();
    wait_meta_daily_key(
        &variant.bin,
        &src_off.work,
        &src_off.repo,
        &src_off.password,
        &b_off_id,
        &orig_id,
    );
    wait_daemon_idle(&src_off.daemon.client, "src_off metadata snapshot settled");
    let repo_off = src_off.repo.clone();
    src_off.daemon.stop();

    let sub_off = variant.sub("offkept");
    let work_off = root.join(&sub_off);
    fs::create_dir_all(&work_off).expect("work");
    let wrapper_off = logging_restic(&work_off, &variant.bin);
    let daemon_off: TestDaemon = spawn_test_daemon(
        root,
        TestDaemonOpts::on_request(&sub_off, &variant.bus_name("M7S386OffKept"), &wrapper_off),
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
    daemon_off.stop();
}

fn verify_parallel_kit_protection_and_offer_clear(root: &Path, variant: &ResticVariant) {
    verify_offer_clear_on_kept(root, variant);
    let label = variant.label;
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
    let kit_pw2 = strong_password();
    rig.fail("fail-remove");
    let kit_err = rig
        .daemon
        .client
        .activate_recovery_kit(rig.id(), &kit_pw2, true, &kit_old_id)
        .expect_err("kit2 renewal with fail-remove keeps kit_old_id pending");
    assert_eq!(key_flow_code(&kit_err), "old_kit_kept");
    rig.heal("fail-remove");
    assert_eq!(
        rig.saved().pending_kit_removal().map(|p| p.key_id.as_str()),
        Some(kit_old_id.as_str()),
        "{label}: (d) kit renewal with fail-remove persisted kit_old_id as pending"
    );
    let old_daily_id = rig.keys(&rig.password).current().id.to_string();
    let pw2 = strong_password();
    rig.fail("fail-remove");
    let err = rig
        .daemon
        .client
        .change_repository_password(rig.id(), &pw2)
        .expect_err("old_daily_key_kept");
    assert_eq!(key_flow_code(&err), "old_daily_key_kept");
    rig.heal("fail-remove");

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

    let pw2_id = rig.keys(&pw2).current().id.to_string();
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
    rig.daemon.stop();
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
