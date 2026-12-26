// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Old daily key offer lifecycle (`AC-M6-06-4`), key write-path ordering & guards (`AC-M6-06-7`),
//! and `OfferToken` / `DismissOldDailyKeyOffer` (`AC-M7-528-4 (c)`).

use crate::common;

use super::{local_dest, repo_keys, restic_direct, stored_repo_password, write_meta_snapshot_raw};
use common::VersionDependent;
use common::daemon_rig::{TestDaemonOpts, TickClock, spawn_test_daemon};
use common::fakes::LockableSecretStore;
use common::fixtures::small_tree;
use common::isolation::{
    ResticVariant, latest_variant, restic_variants_all, run_isolated_test,
    run_isolated_test_with_keyring,
};
use common::key_flow::key_flow_code as zbus_key_flow_code;
use common::state_wait::{assert_dbus_error_name, wait_run_status};
use kestic_core::keys::files::{FlowKind, FlowRecord, KeyRuntimeDir};
use kestic_core::keys::recovery_kit::new_kit_passphrase;
use kestic_core::meta_snapshot::{MetaDocument, MetaKeys};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, KeyId, OfferToken, RunStatus, Source,
};
use kestic_core::restic::quote_shell;
use kestic_core::secrets::{SecretError, SecretKind, SecretStore, SecretValue};
use kestic_daemon::dbus_api::{
    BackendSecrets, KESTIC_OBJECT_PATH, KesticClient, KitActivation, RestoreOverwrite,
    RestoreRequest, RestoreTarget,
};
use kestic_i18n::codes::KeyRole;
use kestic_test_support::config::load_config as load_test_config;
use kestic_test_support::password::strong_password;
use kestic_test_support::repo_template::copy_template_repo_with_passwords;
use kestic_test_support::tools::write_executable;
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

const START: OffsetDateTime = datetime!(2026-12-01 09:00:00 UTC);
const TIMEOUT: Duration = Duration::from_secs(90);

static DAILY_PW: LazyLock<String> = LazyLock::new(strong_password);
static KIT_PW: LazyLock<String> = LazyLock::new(strong_password);

struct KeyWrapper {
    path: PathBuf,
    work: PathBuf,
}

impl KeyWrapper {
    fn create(work: &Path, bin: &Path) -> Self {
        fs::create_dir_all(work).expect("mkdir wrapper work");
        let path = work.join("key-wrapper");
        let q = |name: &str| quote_shell(&work.join(name).to_string_lossy());
        let script = format!(
            "#!/bin/sh\n\
             printf '%s\\n' \"$*\" >> {calls}\n\
             case \" $* \" in\n\
             \x20 *\" key add \"*)\n\
             \x20   [ -f {hook_add} ] && . {hook_add}\n\
             \x20   [ -f {fail_add} ] && {{ echo \"injected add error\" >&2; exit 1; }} ;;\n\
             \x20 *\" snapshots \"*)\n\
             \x20   [ -f {hook_snaps} ] && . {hook_snaps} ;;\n\
             \x20 *\" key list \"*)\n\
             \x20   [ -f {hook_list} ] && . {hook_list} ;;\n\
             \x20 *\" key remove \"*)\n\
             \x20   [ -f {hook_remove} ] && . {hook_remove}\n\
             \x20   [ -f {fail_remove} ] && {{ echo \"injected remove error\" >&2; exit 1; }} ;;\n\
             esac\n\
             exec {bin} \"$@\"\n",
            calls = q("calls.log"),
            hook_add = q("hook-add"),
            fail_add = q("fail-add"),
            hook_snaps = q("hook-snaps"),
            hook_list = q("hook-list"),
            hook_remove = q("hook-remove"),
            fail_remove = q("fail-remove"),
            bin = quote_shell(&bin.to_string_lossy()),
        );
        write_executable(&path, &script);
        Self {
            path,
            work: work.to_path_buf(),
        }
    }

    fn calls(&self) -> Vec<String> {
        fs::read_to_string(self.work.join("calls.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    fn set_marker(&self, name: &str, content: &str) {
        fs::write(self.work.join(name), content).expect("write marker");
    }

    fn clear_marker(&self, name: &str) {
        let _ = fs::remove_file(self.work.join(name));
    }
}

fn seed_offer_repo(
    bin: &Path,
    repo: &Path,
    work: &Path,
    src: &Path,
    backup_id: &str,
) -> (KeyId, KeyId) {
    let tpl = copy_template_repo_with_passwords(bin, repo, &DAILY_PW, Some(&KIT_PW));
    let kit_id = KeyId::parse(tpl.kit_key_id.as_deref().expect("kit id")).expect("kit key id");
    let old_id = KeyId::parse(&tpl.daily_key_id).expect("daily key id");
    let b_meta = Backup::with_id(
        BackupId::parse(backup_id).expect("backup id"),
        "Photos",
        Source::folder(src.to_path_buf()),
        local_dest("A", repo).id,
    )
    .expect("backup");
    let meta = MetaDocument::new(
        &b_meta,
        MetaKeys {
            daily_key_id: Some(old_id.clone()),
            recovery_key_id: Some(kit_id.clone()),
        },
    );
    write_meta_snapshot_raw(
        bin,
        repo,
        &DAILY_PW,
        backup_id,
        &meta.to_bytes(),
        "2026-11-30 12:00:00",
        work,
    );
    (old_id, kit_id)
}

/// AC-M6-06-4 (+ #414): confirmed `RemoveOldDailyKey` removes old key, keeps recovery + new daily
/// keys valid, `DismissOldDailyKeyOffer` keeps all keys, stale/corrupt/NewerFormat meta snapshots
/// are skipped cleanly, and `StartRestore` during barrier-held `RemoveOldDailyKey` waits.
#[test]
fn ac_m6_06_4_remove_or_keep_old_daily_key() {
    run_isolated_test(
        "ac_m6_06_4_remove_or_keep_old_daily_key",
        "KESTIC_M6_06_4_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::KeyList) {
                run_remove_or_keep_old_daily_variant(root, &variant);
            }
        },
    );
}

fn seed_old_daily_repo(bin: &Path, repo: &Path, work: &Path) -> (String, String) {
    let tpl = copy_template_repo_with_passwords(bin, repo, &DAILY_PW, Some(&KIT_PW));
    let kit_id = KeyId::parse(tpl.kit_key_id.as_deref().expect("kit id")).expect("kit id");
    let old_daily_id = KeyId::parse(&tpl.daily_key_id).expect("daily id");

    let src = small_tree(work);
    let out = restic_direct(
        bin,
        repo,
        &DAILY_PW,
        &[
            "backup",
            "--json",
            "--host",
            "old-host",
            "--tag",
            "kestic:dddd4444",
            &src.to_string_lossy(),
        ],
        work,
    );
    assert!(out.status.success());

    let b_meta = Backup::with_id(
        BackupId::parse("dddd4444").expect("id"),
        "Photos",
        Source::folder(src),
        local_dest("A", repo).id,
    )
    .expect("backup");
    let stale_doc = MetaDocument::new(
        &b_meta,
        MetaKeys {
            daily_key_id: Some(KeyId::parse("0".repeat(64)).expect("key id")),
            recovery_key_id: Some(kit_id.clone()),
        },
    );
    write_meta_snapshot_raw(
        bin,
        repo,
        &DAILY_PW,
        "dddd4444",
        &stale_doc.to_bytes(),
        "2026-11-28 12:00:00",
        work,
    );
    let fresh_doc = MetaDocument::new(
        &b_meta,
        MetaKeys {
            daily_key_id: Some(old_daily_id.clone()),
            recovery_key_id: Some(kit_id.clone()),
        },
    );
    write_meta_snapshot_raw(
        bin,
        repo,
        &DAILY_PW,
        "dddd4444",
        &fresh_doc.to_bytes(),
        "2026-11-30 12:00:00",
        work,
    );
    write_meta_snapshot_raw(
        bin,
        repo,
        &DAILY_PW,
        "eeee5555",
        b"{not json",
        "2026-11-30 12:00:00",
        work,
    );
    write_meta_snapshot_raw(
        bin,
        repo,
        &DAILY_PW,
        "ffff6666",
        br#"{"format":99}"#,
        "2026-11-30 12:00:00",
        work,
    );
    (old_daily_id.as_str().to_owned(), kit_id.as_str().to_owned())
}

fn run_remove_or_keep_old_daily_variant(root: &Path, variant: &ResticVariant) {
    let label = variant.label;
    let sub = variant.sub("S06_4");
    let work = root.join(&sub).join("work");
    let repo = work.join("repo");
    let (old_daily_id, kit_id) = seed_old_daily_repo(&variant.bin, &repo, &work);

    let wrapper = KeyWrapper::create(&work.join("wrap"), &variant.bin);
    let daemon = spawn_test_daemon(
        root,
        TestDaemonOpts::on_request(&sub, &variant.bus_name("S06_4"), &wrapper.path),
    );
    let dest_keep = local_dest("KeepFirst", &repo);
    let res_keep = daemon
        .client
        .connect_destination(&dest_keep, &KIT_PW, &BackendSecrets::default(), false)
        .expect("connect");
    let token_keep = res_keep
        .removal_token
        .clone()
        .expect("(d) newest valid metadata produces offer");
    assert_eq!(
        res_keep.old_daily_key.as_ref().map(|k| k.id.as_str()),
        Some(old_daily_id.as_str()),
    );
    assert!(
        res_keep
            .keys
            .iter()
            .any(|k| k.id == kit_id && k.role == KeyRole::Recovery),
    );

    daemon
        .client
        .dismiss_old_daily_key_offer(&token_keep)
        .expect("dismiss offer");
    assert_eq!(
        restic_direct(&variant.bin, &repo, &DAILY_PW, &["snapshots"], &work)
            .status
            .code(),
        Some(0),
    );
    daemon
        .client
        .remove_destination(dest_keep.id.as_str())
        .expect("remove");

    let dest = local_dest("RemoveOld", &repo);
    let res = daemon
        .client
        .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
        .expect("connect 2");
    let token = res.removal_token.expect("removal token");
    let new_daily_pw = stored_repo_password(dest.id.as_str()).expect("stored new daily");
    let snap_id = daemon
        .client
        .list_destination_snapshots(dest.id.as_str())
        .expect("list snapshots")
        .described[0]
        .snapshots[0]
        .id
        .clone();

    let rm_entered = work.join("rm-entered");
    let rm_release = work.join("rm-release");
    let hook_rm = format!(
        "touch {entered}\nwhile [ ! -f {release} ]; do sleep 0.05; done\n",
        entered = quote_shell(&rm_entered.to_string_lossy()),
        release = quote_shell(&rm_release.to_string_lossy()),
    );
    wrapper.set_marker("hook-remove", &hook_rm);

    let bus2 = daemon.bus_name.clone();
    let dest_id2 = dest.id.as_str().to_string();
    let old_id2 = old_daily_id;
    let rm_thread = std::thread::spawn(move || {
        let c = KesticClient::connect(&bus2, KESTIC_OBJECT_PATH).expect("client");
        c.remove_old_daily_key(&dest_id2, &old_id2, &token)
    });
    wait_until_within(TIMEOUT, "key remove enters barrier", || rm_entered.exists());

    let restore_target = work.join("restored");
    let restore_id = daemon
        .client
        .start_restore(&RestoreRequest {
            destination_id: dest.id.as_str().to_string(),
            snapshot_id: snap_id,
            selection: Vec::new(),
            target: RestoreTarget::NewFolder {
                dir: restore_target.to_string_lossy().into_owned(),
            },
            overwrite: RestoreOverwrite::Never,
            preview_id: None,
        })
        .expect("StartRestore queues while RemoveOldDailyKey runs");
    fs::write(&rm_release, b"").expect("release key remove");
    rm_thread
        .join()
        .expect("join rm")
        .expect("RemoveOldDailyKey");
    wrapper.clear_marker("hook-remove");

    assert_eq!(
        wait_run_status(&daemon.client, &restore_id, TIMEOUT),
        RunStatus::Ok,
        "{label}: (e) queued restore finishes Ok"
    );
    assert!(restore_target.join("a.txt").is_file());
    assert_eq!(
        restic_direct(&variant.bin, &repo, &DAILY_PW, &["snapshots"], &work)
            .status
            .code(),
        Some(12),
    );
    assert_eq!(
        restic_direct(&variant.bin, &repo, &KIT_PW, &["snapshots"], &work)
            .status
            .code(),
        Some(0),
    );
    assert_eq!(
        restic_direct(&variant.bin, &repo, &new_daily_pw, &["snapshots"], &work)
            .status
            .code(),
        Some(0),
    );
    daemon.stop();
}

/// AC-M6-06-4 & AC-M6-06-7: Offer rejects wrong key IDs, expires after 10 minutes, and refuses
/// single-use replay.
#[test]
fn ac_m6_06_4_offer_wrong_id_expiry_and_replay_refused() {
    run_isolated_test(
        "ac_m6_06_4_offer_wrong_id_expiry_and_replay_refused",
        "KESTIC_M6_06_OFFER_EXPIRY_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let src = small_tree(&work);
            let repo = work.join("repo");
            let (old_id, _) = seed_offer_repo(&variant.bin, &repo, &work, &src, "gggg7777");
            let clock = Arc::new(TickClock::new(START));
            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts {
                    enable_monitors: false,
                    enable_scheduler: false,
                    ..TestDaemonOpts::new(
                        "OE",
                        &variant.bus_name("S06_OFFER_EXP"),
                        &variant.bin,
                        Arc::clone(&clock) as _,
                    )
                },
            );
            let dest = local_dest("OfferRepo", &repo);
            let res = daemon
                .client
                .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                .expect("connect");
            let token = res.removal_token.expect("token");

            let wrong_key = daemon
                .client
                .remove_old_daily_key(dest.id.as_str(), &"f".repeat(64), &token)
                .expect_err("wrong key_id");
            assert_dbus_error_name(&wrong_key, "net.daester.Kestic.Error.InvalidInput");

            clock.advance(Duration::from_mins(11));
            let expired = daemon
                .client
                .remove_old_daily_key(dest.id.as_str(), old_id.as_str(), &token)
                .expect_err("expired offer");
            assert_dbus_error_name(&expired, "net.daester.Kestic.Error.NotFound");

            let repo_replay = work.join("repo-replay");
            let (rold, _) = seed_offer_repo(&variant.bin, &repo_replay, &work, &src, "gggg2222");
            let dest_replay = local_dest("ReplayRepo", &repo_replay);
            let res5 = daemon
                .client
                .connect_destination(&dest_replay, &KIT_PW, &BackendSecrets::default(), false)
                .expect("connect replay");
            let token5 = res5.removal_token.expect("token replay");
            daemon
                .client
                .remove_old_daily_key(&res5.destination_id, rold.as_str(), &token5)
                .expect("first removal succeeds");
            let replay = daemon
                .client
                .remove_old_daily_key(&res5.destination_id, rold.as_str(), &token5)
                .expect_err("replay refused");
            assert_dbus_error_name(&replay, "net.daester.Kestic.Error.NotFound");
            daemon.stop();
        },
    );
}

/// AC-M6-06-4 & AC-M6-06-7: Offer is invalidated by `UpdateDestinationPassword`,
/// `RemoveDestination`, and daemon restart (which cleans finished `ConnectRecoveryPassphrase`
/// `FlowRecord`s).
#[test]
fn ac_m6_06_4_and_7_offer_invalidated_by_pw_update_remove_and_restart() {
    run_isolated_test(
        "ac_m6_06_4_and_7_offer_invalidated_by_pw_update_remove_and_restart",
        "KESTIC_M6_06_OFFER_RESTART_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let src = small_tree(&work);
            let repo = work.join("repo");
            let (old_id, _) = seed_offer_repo(&variant.bin, &repo, &work, &src, "gggg7777");

            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts::on_request("OR", &variant.bus_name("S06_OFFER_R1"), &variant.bin),
            );
            let dest = local_dest("OfferRepo", &repo);

            let res2 = daemon
                .client
                .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                .expect("connect pw");
            let token2 = res2.removal_token.expect("token pw");
            let stored2 = stored_repo_password(dest.id.as_str()).expect("stored2");
            daemon
                .client
                .update_destination_password(dest.id.as_str(), &stored2)
                .expect("UpdateDestinationPassword");
            assert_dbus_error_name(
                &daemon
                    .client
                    .remove_old_daily_key(dest.id.as_str(), old_id.as_str(), &token2)
                    .expect_err("invalidated by UpdateDestinationPassword"),
                "net.daester.Kestic.Error.NotFound",
            );

            daemon
                .client
                .remove_destination(dest.id.as_str())
                .expect("remove before rm check");
            let res_rm = daemon
                .client
                .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                .expect("connect rm");
            let token_rm = res_rm.removal_token.expect("token rm");
            daemon
                .client
                .remove_destination(dest.id.as_str())
                .expect("remove invalidates offer");
            assert_dbus_error_name(
                &daemon
                    .client
                    .remove_old_daily_key(dest.id.as_str(), old_id.as_str(), &token_rm)
                    .expect_err("invalidated by RemoveDestination"),
                "net.daester.Kestic.Error.NotFound",
            );

            let res3 = daemon
                .client
                .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                .expect("connect restart");
            let token3 = res3.removal_token.expect("token restart");
            let rt_dir = KeyRuntimeDir::from_env().expect("runtime dir");
            plant_flow_record(
                dest.id.as_str(),
                FlowKind::ConnectRecoveryPassphrase,
                vec![old_id.as_str().to_owned()],
                Some("f".repeat(64)),
            );
            daemon.stop();

            let daemon2 = spawn_test_daemon(
                root,
                TestDaemonOpts {
                    set_restic_provider: false,
                    ..TestDaemonOpts::on_request(
                        "OR",
                        &variant.bus_name("S06_OFFER_R2"),
                        &variant.bin,
                    )
                },
            );
            assert!(rt_dir.read_records().is_empty());
            assert_dbus_error_name(
                &daemon2
                    .client
                    .remove_old_daily_key(dest.id.as_str(), old_id.as_str(), &token3)
                    .expect_err("offer gone after daemon restart"),
                "net.daester.Kestic.Error.NotFound",
            );
            assert!(
                daemon2
                    .client
                    .list_destination_snapshots(dest.id.as_str())
                    .expect("dest works")
                    .error_kind
                    .is_none()
            );
            daemon2.stop();
        },
    );
}

/// AC-M6-06-4 & AC-M6-06-7: Offer is invalidated by `ActivateRecoveryKit` (`Active` and
/// `ActiveOldKitKept`).
#[test]
fn ac_m6_06_4_and_7_offer_invalidated_by_kit_renewal_and_old_kit_kept() {
    run_isolated_test(
        "ac_m6_06_4_and_7_offer_invalidated_by_kit_renewal_and_old_kit_kept",
        "KESTIC_M6_06_OFFER_KIT_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let src = small_tree(&work);

            let repo = work.join("repo-kit");
            let (old_id, kit_id) = seed_offer_repo(&variant.bin, &repo, &work, &src, "gggg7777");
            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts::on_request("OK1", &variant.bus_name("S06_OFFER_K1"), &variant.bin),
            );
            let dest = local_dest("OfferKitRepo", &repo);
            let res4 = daemon
                .client
                .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                .expect("connect kit");
            let token4 = res4.removal_token.expect("token kit");
            let new_kit = new_kit_passphrase().expect("new kit");
            assert!(matches!(
                daemon
                    .client
                    .activate_kit(dest.id.as_str(), &new_kit, kit_id.as_str()),
                KitActivation::Active
            ));
            assert_dbus_error_name(
                &daemon
                    .client
                    .remove_old_daily_key(dest.id.as_str(), old_id.as_str(), &token4)
                    .expect_err("invalidated by ActivateRecoveryKit"),
                "net.daester.Kestic.Error.NotFound",
            );
            daemon.stop();

            let repo_kept = work.join("repo-old-kit-kept");
            let (old_kept, k1_id) =
                seed_offer_repo(&variant.bin, &repo_kept, &work, &src, "kkkk3333");
            let kept_wrap = KeyWrapper::create(&work.join("wrap-kept"), &variant.bin);
            let daemon2 = spawn_test_daemon(
                root,
                TestDaemonOpts::on_request(
                    "OK2",
                    &variant.bus_name("S06_OFFER_KEPT"),
                    &kept_wrap.path,
                ),
            );
            let dest_kept = local_dest("OldKitKeptRepo", &repo_kept);
            let res_k = daemon2
                .client
                .connect_destination(&dest_kept, &KIT_PW, &BackendSecrets::default(), false)
                .expect("connect kept");
            let tok_k = res_k.removal_token.expect("tok kept");
            kept_wrap.set_marker("fail-remove", "");
            let new_kit2 = new_kit_passphrase().expect("new kit 2");
            let act_kept =
                daemon2
                    .client
                    .activate_kit(&res_k.destination_id, &new_kit2, k1_id.as_str());
            kept_wrap.clear_marker("fail-remove");
            assert!(matches!(act_kept, KitActivation::ActiveOldKitKept(_)));
            assert_dbus_error_name(
                &daemon2
                    .client
                    .remove_old_daily_key(&res_k.destination_id, old_kept.as_str(), &tok_k)
                    .expect_err("offer cleared on OldKitKept"),
                "net.daester.Kestic.Error.NotFound",
            );
            daemon2.stop();
        },
    );
}

/// AC-M6-06-7 (a): `key add` stands before every `key remove`, and a failing `key add` never
/// calls `key remove` and leaves neither destination nor secret saved.
#[test]
fn ac_m6_06_7_a_key_add_before_remove_and_add_failure() {
    run_isolated_test(
        "ac_m6_06_7_a_key_add_before_remove_and_add_failure",
        "KESTIC_M6_06_7A_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let repo = work.join("repo");
            let src = small_tree(&work);
            let (old_id, _) = seed_offer_repo(&variant.bin, &repo, &work, &src, "hhhh2222");

            let wrapper = KeyWrapper::create(&work.join("wrap"), &variant.bin);
            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts::on_request("7A", &variant.bus_name("S06_7A"), &wrapper.path),
            );
            let dest = local_dest("AddFail", &repo);

            wrapper.set_marker("fail-add", "");
            let err = daemon
                .client
                .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                .expect_err("key add fails");
            wrapper.clear_marker("fail-add");
            assert_eq!(zbus_key_flow_code(&err), "not_added");
            assert!(!wrapper.calls().iter().any(|c| c.contains("key remove")));
            assert_eq!(
                repo_keys(&variant.bin, &repo, &DAILY_PW, &work)
                    .entries()
                    .len(),
                2
            );
            assert_eq!(stored_repo_password(dest.id.as_str()), None);

            let res = daemon
                .client
                .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                .expect("connect succeeds");
            let token = res.removal_token.expect("token");
            daemon
                .client
                .remove_old_daily_key(dest.id.as_str(), old_id.as_str(), &token)
                .expect("remove old key");
            let calls = wrapper.calls();
            let add_pos = calls
                .iter()
                .position(|c| c.contains("key add"))
                .expect("add");
            let rm_pos = calls
                .iter()
                .rposition(|c| c.contains("key remove") && c.contains(old_id.as_str()))
                .expect("remove");
            assert!(add_pos < rm_pos);
            daemon.stop();
        },
    );
}

/// AC-M6-06-7 (b): `restic snapshots` with the new daily password runs before any `key remove`,
/// and a failing proof withdraws the new key; unverifiable reconcile keeps the flow record.
#[test]
fn ac_m6_06_7_b_prove_new_daily_key_before_remove() {
    run_isolated_test(
        "ac_m6_06_7_b_prove_new_daily_key_before_remove",
        "KESTIC_M6_06_7B_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let repo = work.join("repo");
            let src = small_tree(&work);
            let (old_id, _) = seed_offer_repo(&variant.bin, &repo, &work, &src, "iiii3333");

            let wrapper = KeyWrapper::create(&work.join("wrap"), &variant.bin);
            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts::on_request("7B", &variant.bus_name("S06_7B"), &wrapper.path),
            );
            let dest = local_dest("ProveFail", &repo);

            let fail_once = work.join("fail-once-marker");
            fs::write(&fail_once, b"").expect("marker");
            let hook = format!(
                "case \" $* \" in\n\
                 \x20 *\" snapshots \"*\" --key-hint \"*) [ -f {m} ] && {{ rm -f {m}; exit 1; }} ;;\n\
                 esac\n",
                m = quote_shell(&fail_once.to_string_lossy()),
            );
            wrapper.set_marker("hook-snaps", &hook);
            let err = daemon
                .client
                .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                .expect_err("prove fails");
            wrapper.clear_marker("hook-snaps");

            assert_eq!(zbus_key_flow_code(&err), "unverifiable");
            assert!(
                !wrapper
                    .calls()
                    .iter()
                    .any(|c| c.contains("key remove") && c.contains(old_id.as_str())),
            );
            assert_eq!(
                repo_keys(&variant.bin, &repo, &DAILY_PW, &work)
                    .entries()
                    .len(),
                2
            );
            assert_eq!(stored_repo_password(dest.id.as_str()), None);

            let add_ran = work.join("unv-add-ran");
            wrapper.set_marker(
                "hook-add",
                &format!("touch {}\n", quote_shell(&add_ran.to_string_lossy())),
            );
            wrapper.set_marker(
                "hook-list",
                &format!(
                    "if [ -f {} ]; then exit 1; fi\n",
                    quote_shell(&add_ran.to_string_lossy())
                ),
            );
            let rt_dir = KeyRuntimeDir::from_env().expect("runtime dir");
            let dest_unv = local_dest("UnverifiableAdd", &repo);
            let unv_err = daemon
                .client
                .connect_destination(&dest_unv, &KIT_PW, &BackendSecrets::default(), false)
                .expect_err("unverifiable add fails");
            wrapper.clear_marker("hook-add");
            wrapper.clear_marker("hook-list");
            let _ = fs::remove_file(&add_ran);
            assert_eq!(zbus_key_flow_code(&unv_err), "unverifiable");
            assert!(rt_dir.read_records().iter().any(|r| {
                r.destination == dest_unv.id
                    && r.record
                        .as_ref()
                        .is_some_and(|rec| rec.kind == FlowKind::ConnectRecoveryPassphrase)
            }));
            daemon.stop();
        },
    );
}

/// AC-M6-06-7 (c): New daily password is stored and read back from Secret Service before any
/// `key remove`; a failing SecretStore leaves all old keys untouched and saves nothing.
#[test]
fn ac_m6_06_7_c_secret_store_failure_leaves_keys_untouched() {
    run_isolated_test_with_keyring(
        "ac_m6_06_7_c_secret_store_failure_leaves_keys_untouched",
        "KESTIC_M6_06_7C_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let repo = work.join("repo");
            let src = small_tree(&work);
            let (old_id, _) = seed_offer_repo(&variant.bin, &repo, &work, &src, "jjjj4444");

            let lockable = Arc::new(LockableSecretStore::new(true));
            let wrapper = KeyWrapper::create(&work.join("wrap"), &variant.bin);
            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts {
                    secret_store: Some(lockable),
                    ..TestDaemonOpts::on_request("7C", &variant.bus_name("S06_7C"), &wrapper.path)
                },
            );
            let dest = local_dest("StoreFail", &repo);
            let err = daemon
                .client
                .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                .expect_err("upfront locked secret store fails");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.SecretStoreLocked");
            assert!(!wrapper.calls().iter().any(|c| c.contains("key add")));
            assert!(
                load_test_config(&daemon.config_path)
                    .expect("cfg")
                    .destinations
                    .is_empty()
            );
            daemon.stop();

            for (suffix, lock_on_set) in [("7C_B", false), ("7C_L", true)] {
                let calls_before = wrapper.calls().len();
                let store = Arc::new(FailingSetStore { lock_on_set });
                let daemon_post = spawn_test_daemon(
                    root,
                    TestDaemonOpts {
                        secret_store: Some(store),
                        ..TestDaemonOpts::on_request(
                            suffix,
                            &variant.bus_name(&format!("S06_{suffix}")),
                            &wrapper.path,
                        )
                    },
                );
                let post_dest = local_dest(&format!("StoreFail-{suffix}"), &repo);
                let post_err = daemon_post
                    .client
                    .connect_destination(&post_dest, &KIT_PW, &BackendSecrets::default(), false)
                    .expect_err("post-key-add store failure fails");
                if lock_on_set {
                    assert_dbus_error_name(&post_err, "net.daester.Kestic.Error.SecretStoreLocked");
                } else {
                    assert_eq!(zbus_key_flow_code(&post_err), "secret_not_secured");
                }
                let post_calls = &wrapper.calls()[calls_before..];
                assert!(post_calls.iter().any(|c| c.contains("key add")));
                assert!(
                    !post_calls
                        .iter()
                        .any(|c| c.contains("key remove") && c.contains(old_id.as_str()))
                );
                assert_eq!(
                    repo_keys(&variant.bin, &repo, &DAILY_PW, &work)
                        .entries()
                        .len(),
                    2
                );
                daemon_post.stop();
            }
        },
    );
}

struct FailingSetStore {
    lock_on_set: bool,
}

impl SecretStore for FailingSetStore {
    fn set_secret(
        &self,
        _target_id: &DestinationId,
        kind: &SecretKind,
        _value: &SecretValue,
    ) -> Result<(), SecretError> {
        if *kind == SecretKind::Repo {
            return Err(if self.lock_on_set {
                SecretError::LockedOrPromptRequired("locked during store".to_string())
            } else {
                SecretError::BackendUnavailable("store backend failed".to_string())
            });
        }
        Ok(())
    }

    fn get_secret(
        &self,
        _target_id: &DestinationId,
        _kind: &SecretKind,
    ) -> Result<Option<SecretValue>, SecretError> {
        Ok(None)
    }

    fn delete_secret(
        &self,
        _target_id: &DestinationId,
        _kind: &SecretKind,
    ) -> Result<(), SecretError> {
        Ok(())
    }

    fn check_availability(&self) -> Result<(), SecretError> {
        Ok(())
    }
}

/// Regression: expired `OldDailyKeyOffer` is pruned actively by the daemon's periodic tick even
/// when `enable_scheduler` is false.
#[test]
fn ac_m6_06_4_expired_offer_pruned_actively_without_scheduler() {
    run_isolated_test(
        "ac_m6_06_4_expired_offer_pruned_actively_without_scheduler",
        "KESTIC_M6_06_4_ACTIVE_EXP_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let repo = work.join("repo");
            let src = small_tree(&work);
            let (old_id, _) = seed_offer_repo(&variant.bin, &repo, &work, &src, "eeee5555");

            let clock = Arc::new(TickClock::new(START));
            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts {
                    enable_monitors: false,
                    enable_scheduler: false,
                    scheduler_tick_counter: Some(clock.tick_counter()),
                    ..TestDaemonOpts::new(
                        "AE",
                        &variant.bus_name("S06_ACT_EXP"),
                        &variant.bin,
                        Arc::clone(&clock) as _,
                    )
                },
            );
            clock.count_ticks_of(daemon.thread_id());

            let dest = local_dest("ActiveExpiryRepo", &repo);
            let res = daemon
                .client
                .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                .expect("connect");
            let token = res.removal_token.expect("offer token");

            clock.advance(Duration::from_mins(11));
            clock.wait_ticks(2);
            clock.set(START + time::Duration::minutes(1));

            let err = daemon
                .client
                .remove_old_daily_key(&res.destination_id, old_id.as_str(), &token)
                .expect_err("offer must already have been pruned actively");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.NotFound");
            daemon.stop();
        },
    );
}

fn plant_flow_record(
    dest_id: &str,
    kind: FlowKind,
    before_ids: Vec<String>,
    new_id: Option<String>,
) {
    let record_dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .expect("XDG_RUNTIME_DIR")
        .join("kestic/key-flows");
    fs::create_dir_all(&record_dir).expect("mkdir key-flows");
    let record = FlowRecord {
        kind,
        destination_id: dest_id.to_string(),
        before_ids,
        new_id,
        started: "2026-12-01T09:00:00Z".to_string(),
        pid: 999_999,
    };
    fs::write(
        record_dir.join(format!("key-flow-{dest_id}.json")),
        serde_json::to_vec(&record).expect("serialize flow record"),
    )
    .expect("write flow record");
}

/// Regression: `left_over_key` ignores `FlowKind::ConnectRecoveryPassphrase` and current keys.
#[test]
fn ac_m6_06_7_surviving_connect_or_current_flow_record_does_not_wedge_kit_activation() {
    run_isolated_test(
        "ac_m6_06_7_surviving_connect_or_current_flow_record_does_not_wedge_kit_activation",
        "KESTIC_M6_06_7_WEDGE_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let repo_a = work.join("repo-a");
            let tpl_a = copy_template_repo_with_passwords(&variant.bin, &repo_a, &DAILY_PW, None);
            let repo_b = work.join("repo-b");
            let tpl_b = copy_template_repo_with_passwords(&variant.bin, &repo_b, &DAILY_PW, None);

            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts::on_request("WDG", &variant.bus_name("S06_WEDGE"), &variant.bin),
            );
            let dest_a = local_dest("WedgeA", &repo_a);
            let res_a = daemon
                .client
                .connect_destination(&dest_a, &DAILY_PW, &BackendSecrets::default(), false)
                .expect("connect A");
            plant_flow_record(
                &res_a.destination_id,
                FlowKind::ConnectRecoveryPassphrase,
                vec![],
                Some(tpl_a.daily_key_id),
            );
            let act_a = daemon.client.activate_kit(
                &res_a.destination_id,
                &new_kit_passphrase().expect("kit"),
                "",
            );
            assert!(matches!(act_a, KitActivation::Active));
            assert!(
                load_test_config(&daemon.config_path)
                    .expect("cfg a")
                    .destination(&dest_a.id)
                    .expect("saved a")
                    .pending_kit_removal()
                    .is_none()
            );

            let dest_b = local_dest("WedgeB", &repo_b);
            let res_b = daemon
                .client
                .connect_destination(&dest_b, &DAILY_PW, &BackendSecrets::default(), false)
                .expect("connect B");
            plant_flow_record(
                &res_b.destination_id,
                FlowKind::CreateRecoveryKit,
                vec![],
                Some(tpl_b.daily_key_id),
            );
            let act_b = daemon.client.activate_kit(
                &res_b.destination_id,
                &new_kit_passphrase().expect("kit"),
                "",
            );
            assert!(matches!(act_b, KitActivation::Active));
            assert!(
                load_test_config(&daemon.config_path)
                    .expect("cfg b")
                    .destination(&dest_b.id)
                    .expect("saved b")
                    .pending_kit_removal()
                    .is_none()
            );
            daemon.stop();
        },
    );
}

/// AC-M6-06-7 (d): Fresh `key list` verifies full 64-hex ID and `OldDailyKey` role before
/// `key remove`, tested against restic 0.18.0 and current.
#[test]
fn ac_m6_06_7_d_key_list_id_and_role_checked_before_remove() {
    run_isolated_test(
        "ac_m6_06_7_d_key_list_id_and_role_checked_before_remove",
        "KESTIC_M6_06_7D_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::KeyList) {
                run_key_list_guard_cases(root, &variant);
            }
        },
    );
}

fn run_key_list_guard_cases(root: &Path, variant: &ResticVariant) {
    let label = variant.label;
    let sub = variant.sub("S06_7D");
    let work = root.join(&sub).join("work");
    let repo = work.join("repo");
    let src = small_tree(&work);
    let (old_id, kit_id) = seed_offer_repo(&variant.bin, &repo, &work, &src, "kkkk2222");
    let keys = repo_keys(&variant.bin, &repo, &DAILY_PW, &work);

    let wrapper = KeyWrapper::create(&work.join("wrap"), &variant.bin);
    let daemon = spawn_test_daemon(
        root,
        TestDaemonOpts::on_request(&sub, &variant.bus_name("S06_7D"), &wrapper.path),
    );
    let dest = local_dest("CheckRole", &repo);

    for (case_name, wrong_user, omit_old, old_current) in [
        ("role mismatch", true, false, false),
        ("missing id", false, true, false),
        ("marked current", false, false, true),
    ] {
        let res = daemon
            .client
            .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
            .expect("connect");
        let token = res.removal_token.expect("token");
        let new_daily_id = res
            .keys
            .iter()
            .find(|k| k.role == KeyRole::Daily && k.id != old_id.as_str())
            .expect("new daily key")
            .id
            .clone();

        let mut entries = vec![
            serde_json::json!({
                "current": !old_current,
                "id": new_daily_id,
                "userName": "u",
                "hostName": "h",
                "created": "2026-12-01 09:00:00"
            }),
            serde_json::json!({
                "current": false,
                "id": kit_id,
                "userName": "u",
                "hostName": "h",
                "created": "2026-12-01 09:00:00"
            }),
        ];
        if !omit_old {
            entries.push(serde_json::json!({
                "current": old_current,
                "id": old_id,
                "userName": if wrong_user { "wrong-user" } else { keys.current().owner.user() },
                "hostName": keys.current().owner.host(),
                "created": keys.current().created
            }));
        }
        let forged_list = serde_json::Value::Array(entries).to_string();
        let list_hook = if old_current {
            format!(
                "case \" $* \" in *\" --key-hint \"*) ;; *) printf '%s\\n' {}; exit 0 ;; esac\n",
                quote_shell(&forged_list)
            )
        } else {
            format!(
                "case \" $* \" in *\" --key-hint {kit_id} \"*) ;; *) printf '%s\\n' {}; exit 0 ;; esac\n",
                quote_shell(&forged_list)
            )
        };
        wrapper.set_marker("hook-list", &list_hook);
        let calls_before = wrapper.calls().len();
        let err = daemon
            .client
            .remove_old_daily_key(dest.id.as_str(), old_id.as_str(), &token)
            .expect_err(&format!("{case_name} refused"));
        wrapper.clear_marker("hook-list");
        assert_eq!(
            zbus_key_flow_code(&err),
            "removal_refused",
            "{label}: {case_name}"
        );
        assert!(
            !wrapper.calls()[calls_before..]
                .iter()
                .any(|c| c.contains("key remove"))
        );
        daemon
            .client
            .remove_destination(dest.id.as_str())
            .expect("cleanup");
    }
    daemon.stop();
}

/// AC-M6-06-7 (d, e): Normal removal proves both staying keys and lists keys before `key remove`
/// against both restic 0.18.0 and current.
#[test]
fn ac_m6_06_7_e_staying_keys_proven_and_checked_happy_path() {
    run_isolated_test(
        "ac_m6_06_7_e_staying_keys_proven_and_checked_happy_path",
        "KESTIC_M6_06_7E_HAPPY_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::KeyList) {
                let label = variant.label;
                let sub = variant.sub("S06_7EH");
                let work = root.join(&sub).join("work");
                let repo = work.join("repo");
                let src = small_tree(&work);
                let (old_id, kit_id) =
                    seed_offer_repo(&variant.bin, &repo, &work, &src, "mmmm3333");
                let wrapper = KeyWrapper::create(&work.join("wrap"), &variant.bin);
                let daemon = spawn_test_daemon(
                    root,
                    TestDaemonOpts::on_request(&sub, &variant.bus_name("S06_7EH"), &wrapper.path),
                );
                let dest = local_dest("StayKeys", &repo);

                let res_ok = daemon
                    .client
                    .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                    .expect("connect ok");
                let tok_ok = res_ok.removal_token.expect("tok ok");
                let new_daily_ok = res_ok
                    .keys
                    .iter()
                    .find(|k| k.role == KeyRole::Daily && k.id != old_id.as_str())
                    .expect("new daily ok")
                    .id
                    .clone();
                let calls_before = wrapper.calls().len();
                daemon
                    .client
                    .remove_old_daily_key(dest.id.as_str(), old_id.as_str(), &tok_ok)
                    .expect("remove old key");
                let rm_calls = &wrapper.calls()[calls_before..];
                let rm_pos = rm_calls
                    .iter()
                    .position(|c| c.contains("key remove"))
                    .expect("rm");
                assert!(
                    rm_calls[..rm_pos]
                        .iter()
                        .any(|c| c.contains("snapshots") && c.contains(&new_daily_ok)),
                    "{label}"
                );
                assert!(
                    rm_calls[..rm_pos]
                        .iter()
                        .any(|c| c.contains("snapshots") && c.contains(kit_id.as_str())),
                    "{label}"
                );
                assert!(
                    rm_calls[..rm_pos].iter().any(|c| c.contains("key list")),
                    "{label}"
                );
                daemon.stop();
            }
        },
    );
}

/// AC-M6-06-7 (e): Proof failure of recovery key or new daily key returns `proof_failed` and
/// never invokes `key remove`.
#[test]
fn ac_m6_06_7_e_staying_keys_proof_failures_abort_removal() {
    run_isolated_test(
        "ac_m6_06_7_e_staying_keys_proof_failures_abort_removal",
        "KESTIC_M6_06_7E_PROOF_FAIL_INNER",
        |root| {
            let variant = latest_variant();
            let sub = variant.sub("S06_7EP");
            let work = root.join(&sub).join("work");
            let repo = work.join("repo");
            let src = small_tree(&work);
            let (old_id, kit_id) = seed_offer_repo(&variant.bin, &repo, &work, &src, "mmmm3333");
            let wrapper = KeyWrapper::create(&work.join("wrap"), &variant.bin);
            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts::on_request(&sub, &variant.bus_name("S06_7EP"), &wrapper.path),
            );
            let dest = local_dest("StayKeysProof", &repo);

            let ctx = StepFailCtx {
                client: &daemon.client,
                wrapper: &wrapper,
                dest: &dest,
                old_id: old_id.as_str(),
            };
            let res1 = daemon
                .client
                .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                .expect("connect 1");
            let tok1 = res1.removal_token.expect("tok1");
            let fail_rec = format!(
                "case \" $* \" in *\" snapshots \"*\" --key-hint {kit_id}\"*) exit 12 ;; esac\n"
            );
            assert_step_failure_with_token(&ctx, &tok1, "hook-snaps", &fail_rec, "proof_failed");
            daemon
                .client
                .remove_destination(dest.id.as_str())
                .expect("rm 1");

            let res2 = daemon
                .client
                .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                .expect("connect 2");
            let tok2 = res2.removal_token.expect("tok2");
            let new_daily2 = res2
                .keys
                .iter()
                .find(|k| k.role == KeyRole::Daily && k.id != old_id.as_str())
                .expect("new daily key 2")
                .id
                .clone();
            let fail_daily = format!(
                "case \" $* \" in *\" snapshots \"*\" --key-hint {new_daily2}\"*) exit 12 ;; esac\n"
            );
            assert_step_failure_with_token(&ctx, &tok2, "hook-snaps", &fail_daily, "proof_failed");
            daemon
                .client
                .remove_destination(dest.id.as_str())
                .expect("rm 2");
            daemon.stop();
        },
    );
}

/// AC-M6-06-7 (e): Post-removal key list detects `NotRemoved` and `StayingKeyLost`.
#[test]
fn ac_m6_06_7_e_post_removal_not_removed_and_staying_key_lost() {
    run_isolated_test(
        "ac_m6_06_7_e_post_removal_not_removed_and_staying_key_lost",
        "KESTIC_M6_06_7E_POST_RM_INNER",
        |root| {
            let variant = latest_variant();
            let sub = variant.sub("S06_7ER");
            let work = root.join(&sub).join("work");
            let repo = work.join("repo");
            let src = small_tree(&work);
            let (old_id, _) = seed_offer_repo(&variant.bin, &repo, &work, &src, "mmmm3333");
            let wrapper = KeyWrapper::create(&work.join("wrap"), &variant.bin);
            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts::on_request(&sub, &variant.bus_name("S06_7ER"), &wrapper.path),
            );
            let dest = local_dest("StayKeysPost", &repo);

            let res_nr = daemon
                .client
                .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                .expect("connect nr");
            let tok_nr = res_nr.removal_token.expect("tok nr");
            wrapper.set_marker("hook-remove", "exit 0\n");
            let nr_err = daemon
                .client
                .remove_old_daily_key(dest.id.as_str(), old_id.as_str(), &tok_nr)
                .expect_err("NotRemoved failed");
            wrapper.clear_marker("hook-remove");
            assert_eq!(zbus_key_flow_code(&nr_err), "not_removed");
            daemon
                .client
                .remove_destination(dest.id.as_str())
                .expect("rm nr");

            let rm_flag = work.join("rm-ran");
            let res_sk = daemon
                .client
                .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                .expect("connect sk");
            let tok_sk = res_sk.removal_token.expect("tok sk");
            let new_daily_sk = res_sk
                .keys
                .iter()
                .find(|k| k.role == KeyRole::Daily && k.id != old_id.as_str())
                .expect("new daily sk")
                .id
                .clone();
            let list_drop = serde_json::json!([
                {"current": true, "id": new_daily_sk, "userName": "u", "hostName": "h", "created": "2026-12-01 09:00:00"}
            ])
            .to_string();
            wrapper.set_marker(
                "hook-remove",
                &format!(
                    "touch {}\nexit 0\n",
                    quote_shell(&rm_flag.to_string_lossy())
                ),
            );
            wrapper.set_marker(
                "hook-list",
                &format!(
                    "if [ -f {} ]; then printf '%s\\n' {}; exit 0; fi\n",
                    quote_shell(&rm_flag.to_string_lossy()),
                    quote_shell(&list_drop),
                ),
            );
            let sk_err = daemon
                .client
                .remove_old_daily_key(dest.id.as_str(), old_id.as_str(), &tok_sk)
                .expect_err("StayingKeyLost failed");
            wrapper.clear_marker("hook-remove");
            wrapper.clear_marker("hook-list");
            let _ = fs::remove_file(&rm_flag);
            assert_eq!(zbus_key_flow_code(&sk_err), "staying_key_lost");
            daemon.stop();
        },
    );
}

struct StepFailCtx<'a> {
    client: &'a KesticClient,
    wrapper: &'a KeyWrapper,
    dest: &'a Destination,
    old_id: &'a str,
}

fn assert_step_failure_with_token(
    ctx: &StepFailCtx<'_>,
    token: &str,
    marker: &str,
    hook: &str,
    expected_code: &str,
) {
    ctx.wrapper.set_marker(marker, hook);
    let calls_before = ctx.wrapper.calls().len();
    let err = ctx
        .client
        .remove_old_daily_key(ctx.dest.id.as_str(), ctx.old_id, token)
        .expect_err("step failed");
    ctx.wrapper.clear_marker(marker);
    assert_eq!(zbus_key_flow_code(&err), expected_code);
    assert!(
        !ctx.wrapper.calls()[calls_before..]
            .iter()
            .any(|c| c.contains("key remove"))
    );
}

/// AC-M7-528-4 (c): `OldDailyKeyOffer` issues a valid `OfferToken`, `DismissOldDailyKeyOffer`
/// succeeds idempotently, and `RemoveOldDailyKey` gives `ReadOnlyDestination` precedence over
/// an invalid token.
#[test]
fn ac_m7_528_4_c_offer_token_read_only_precedence_and_idempotent_dismiss() {
    run_isolated_test(
        "ac_m7_528_4_c_offer_token_read_only_precedence_and_idempotent_dismiss",
        "KESTIC_M7_528_4C_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let repo = work.join("repo");
            let src = small_tree(&work);
            let (old_daily_id, _) = seed_offer_repo(&variant.bin, &repo, &work, &src, "mmmm4444");

            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts::on_request("C1", &variant.bus_name("S528_4C"), &variant.bin),
            );
            let dest = local_dest("OfferTokenRepo", &repo);
            let connected = daemon
                .client
                .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                .expect("connect with recovery passphrase");
            let token = connected.removal_token.expect("removal token");
            assert!(OfferToken::parse(&token).is_ok());

            daemon
                .client
                .dismiss_old_daily_key_offer(&token)
                .expect("first dismiss");
            daemon
                .client
                .dismiss_old_daily_key_offer(&token)
                .expect("second dismiss");
            daemon
                .client
                .dismiss_old_daily_key_offer("tok")
                .expect("non-OfferToken dismiss");

            assert_dbus_error_name(
                &daemon
                    .client
                    .remove_old_daily_key(dest.id.as_str(), old_daily_id.as_str(), &token)
                    .expect_err("dismissed token rejected"),
                "net.daester.Kestic.Error.NotFound",
            );

            let config_path = daemon.config_path.clone();
            daemon.stop();
            let mut cfg = load_test_config(&config_path).expect("reload config");
            cfg.destinations[0].read_only = true;
            kestic_core::config::save_config(&config_path, &cfg).expect("save read_only");

            let daemon_ro = spawn_test_daemon(
                root,
                TestDaemonOpts {
                    set_restic_provider: false,
                    ..TestDaemonOpts::on_request(
                        "C1",
                        &variant.bus_name("S528_4C_RO"),
                        &variant.bin,
                    )
                },
            );
            assert_dbus_error_name(
                &daemon_ro
                    .client
                    .remove_old_daily_key(dest.id.as_str(), old_daily_id.as_str(), "tok")
                    .expect_err("read-only rejects remove_old_daily_key"),
                "net.daester.Kestic.Error.ReadOnlyDestination",
            );
            daemon_ro.stop();
        },
    );
}
