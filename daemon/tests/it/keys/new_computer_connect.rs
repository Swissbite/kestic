// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Connecting an existing repository on a new computer (`M6-S06a`: `AC-M6-06-1`..`3`,
//! `AC-M6-06-5`): daily password vs. recovery passphrase, concurrent races & forged-field guards,
//! password files & rollback, and restoring an adopted backup.

use crate::common;

use common::VersionDependent;
use common::daemon_rig::{DaemonRig, TestDaemonOpts, spawn_test_daemon};
use common::fixtures::{add_local_backup, small_tree};
use common::isolation::{
    isolated_secret_store, latest_variant, restic_variants_all, run_isolated_test,
    run_isolated_test_with_keyring,
};
use common::restic_spy::restic_repo_cmd;
use common::revision::UpdateNow;
use common::state_wait::{assert_dbus_error_name, dbus_error_kind, wait_run_status};
use kestic_core::config::save_config;
use kestic_core::keys::list::KeyList;
use kestic_core::keys::password::is_acceptable_password;
use kestic_core::meta_snapshot::{MetaDocument, MetaKeys, parse_meta_document};
use kestic_core::model::{
    ActiveRecoveryKit, Backup, BackupId, Destination, DestinationId, DestinationKind, KeyId,
    KeyOwner, MaintenanceEntrySchedule, PendingKeyRemoval, RunStatus, Source,
};
use kestic_core::restic::quote_shell;
use kestic_core::secrets::{SecretKind, SecretStore};
use kestic_daemon::dbus_api::{
    BackendSecrets, DaemonStateDto, KESTIC_OBJECT_PATH, KesticClient, KitActivation,
    RestoreOverwrite, RestoreRequest, RestoreTarget,
};
use kestic_i18n::codes::{DestinationUpdateOutcome, ServiceErrorCode};
use kestic_test_support::config::load_config as load_test_config;
use kestic_test_support::password::{assert_no_secret, strong_password};
use kestic_test_support::repo_template::copy_template_repo_with_passwords;
use kestic_test_support::tools::{RestServerGuard, write_executable};
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::LazyLock;
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

const START: OffsetDateTime = datetime!(2026-12-01 09:00:00 UTC);
const TIMEOUT: Duration = Duration::from_secs(90);

static DAILY_PW: LazyLock<String> = LazyLock::new(strong_password);
static KIT_PW: LazyLock<String> = LazyLock::new(strong_password);

fn restic_direct(bin: &Path, repo: &Path, password: &str, args: &[&str], dir: &Path) -> Output {
    fs::create_dir_all(dir).expect("mkdir direct");
    let pw_file = dir.join("direct.pw");
    fs::write(&pw_file, password).expect("write pw");
    fs::set_permissions(&pw_file, fs::Permissions::from_mode(0o600)).expect("chmod pw");
    let out = Command::new(bin)
        .arg("-r")
        .arg(repo)
        .arg("--password-file")
        .arg(&pw_file)
        .args(args)
        .env("RESTIC_CACHE_DIR", dir.join("cache"))
        .output()
        .expect("spawn restic");
    let _ = fs::remove_file(&pw_file);
    out
}

fn repo_keys(bin: &Path, repo: &Path, password: &str, dir: &Path) -> KeyList {
    let out = restic_direct(bin, repo, password, &["key", "list", "--json"], dir);
    assert!(
        out.status.success(),
        "key list failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    KeyList::parse(&String::from_utf8_lossy(&out.stdout)).expect("parse key list")
}

fn write_snapshot_with_host(
    bin: &Path,
    repo: &Path,
    password: &str,
    src: &Path,
    host: &str,
    tags: &[&str],
    dir: &Path,
) {
    let mut args = vec!["backup", "--json", "--host", host];
    for tag in tags {
        args.extend(["--tag", tag]);
    }
    let src_str = src.to_string_lossy().into_owned();
    args.push(&src_str);
    let out = restic_direct(bin, repo, password, &args, dir);
    assert!(
        out.status.success(),
        "backup failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn write_meta_snapshot_raw(
    bin: &Path,
    repo: &Path,
    password: &str,
    backup_id: &str,
    payload: &[u8],
    time_str: &str,
    dir: &Path,
) {
    let pw_file = dir.join("meta.pw");
    fs::write(&pw_file, password).expect("write pw");
    fs::set_permissions(&pw_file, fs::Permissions::from_mode(0o600)).expect("chmod pw");
    let tag = format!("kestic-meta:{backup_id}");
    let mut child = Command::new(bin)
        .args([
            "-r",
            &repo.to_string_lossy(),
            "--password-file",
            &pw_file.to_string_lossy(),
            "backup",
            "--stdin",
            "--stdin-filename",
            "kestic-meta.json",
            "--tag",
            &tag,
            "--host",
            "other-host",
            "--time",
            time_str,
        ])
        .env("RESTIC_CACHE_DIR", dir.join("cache"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn restic");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(payload)
        .expect("write meta payload");
    let out = child.wait_with_output().expect("wait restic");
    let _ = fs::remove_file(&pw_file);
    assert!(
        out.status.success(),
        "meta backup failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn make_sample_backup(dest_id: &DestinationId, id: &str, src: &Path) -> Backup {
    Backup::with_id(
        BackupId::parse(id).expect("backup id"),
        "Photos",
        Source::folder(src.to_path_buf()),
        dest_id.clone(),
    )
    .expect("backup")
}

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
             [ -f {hook_any} ] && . {hook_any}\n\
             case \" $* \" in\n\
             \x20 *\" key add \"*) [ -f {hook_add} ] && . {hook_add} ;;\n\
             \x20 *\" snapshots \"*) [ -f {hook_snaps} ] && . {hook_snaps} ;;\n\
             esac\n\
             exec {bin} \"$@\"\n",
            calls = q("calls.log"),
            hook_any = q("hook-any"),
            hook_add = q("hook-add"),
            hook_snaps = q("hook-snaps"),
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

fn local_dest(name: &str, repo: &Path) -> Destination {
    Destination::new(
        name,
        DestinationKind::Local {
            path: repo.to_path_buf(),
        },
    )
    .expect("local dest")
}

fn stored_repo_password(dest_id: &str) -> Option<String> {
    let dest_id = DestinationId::parse(dest_id).expect("valid dest id");
    isolated_secret_store()
        .get_secret(&dest_id, &SecretKind::Repo)
        .expect("read repo secret")
        .and_then(|v| v.as_str().ok().map(str::to_owned))
}

fn wait_daemon_idle(client: &KesticClient, what: &str) {
    wait_until_within(TIMEOUT, what, || {
        client.get_state().is_ok_and(|s| {
            s.backups.iter().all(|b| !b.meta_pending)
                && s.destinations.iter().all(|d| !d.busy)
                && s.recent_runs
                    .iter()
                    .all(|r| !matches!(r.status(), RunStatus::Pending | RunStatus::Running))
        })
    });
}

fn seed_repo_with_meta(
    bin: &Path,
    repo: &Path,
    src: &Path,
    backup_id: &str,
    write_snap: bool,
    work: &Path,
) -> (KeyList, KeyId) {
    let tpl = copy_template_repo_with_passwords(bin, repo, &DAILY_PW, Some(&KIT_PW));
    let kit_id = KeyId::parse(tpl.kit_key_id.as_deref().expect("kit id")).expect("kit key id");
    let keys = repo_keys(bin, repo, &DAILY_PW, work);
    if write_snap {
        write_snapshot_with_host(
            bin,
            repo,
            &DAILY_PW,
            src,
            "other-computer",
            &[&format!("kestic:{backup_id}")],
            work,
        );
    }
    let b_meta = make_sample_backup(&local_dest("A", repo).id, backup_id, src);
    let meta_doc = MetaDocument::new(
        &b_meta,
        MetaKeys {
            daily_key_id: Some(keys.current().id.clone()),
            recovery_key_id: Some(kit_id.clone()),
        },
    );
    write_meta_snapshot_raw(
        bin,
        repo,
        &DAILY_PW,
        backup_id,
        &meta_doc.to_bytes(),
        "2026-11-30 12:00:00",
        work,
    );
    (keys, kit_id)
}

/// AC-M6-06-1: Given an empty instance B, connecting with daily password OR recovery passphrase
/// (auto-detected and via `as_recovery_passphrase`) succeeds and lists snapshots.
#[test]
fn ac_m6_06_1_connect_with_daily_password_or_recovery_passphrase() {
    run_isolated_test(
        "ac_m6_06_1_connect_with_daily_password_or_recovery_passphrase",
        "KESTIC_M6_06_1_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let src = work.join("src");
            small_tree(&src);

            let repo1 = work.join("repo-daily");
            seed_repo_with_meta(&variant.bin, &repo1, &src, "aaaa2222", true, &work);

            let repo2 = work.join("repo-recovery-meta");
            let (keys2, kit2_id) =
                seed_repo_with_meta(&variant.bin, &repo2, &src, "bbbb2222", true, &work);

            let repo3 = work.join("repo-recovery-flag");
            let tpl3 =
                copy_template_repo_with_passwords(&variant.bin, &repo3, &DAILY_PW, Some(&KIT_PW));
            let kit3_id = tpl3.kit_key_id.expect("kit3 id");
            write_snapshot_with_host(
                &variant.bin,
                &repo3,
                &DAILY_PW,
                &src,
                "other-computer",
                &["manual-tag"],
                &work,
            );

            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts::on_request("B", &variant.bus_name("S06_1"), &variant.bin),
            );
            let client = &daemon.client;

            let dest1 = local_dest("DailyRepo", &repo1);
            let res1 = client
                .connect_destination(&dest1, &DAILY_PW, &BackendSecrets::default(), false)
                .expect("(a) connect with daily password succeeds");
            assert!(!res1.used_recovery_passphrase && !res1.new_daily_key_added);
            assert!(res1.removal_token.is_none() && res1.old_daily_key.is_none());

            let dest2 = local_dest("RecMetaRepo", &repo2);
            let res2 = client
                .connect_destination(&dest2, &KIT_PW, &BackendSecrets::default(), false)
                .expect("(a) connect with recovery passphrase (auto-detected)");
            assert!(res2.used_recovery_passphrase && res2.new_daily_key_added);
            assert!(res2.removal_token.is_some());
            assert_eq!(
                res2.old_daily_key.as_ref().map(|k| k.id.as_str()),
                Some(keys2.current().id.as_str()),
            );

            let dest3 = local_dest("RecFlagRepo", &repo3);
            let res3 = client
                .connect_destination(&dest3, &KIT_PW, &BackendSecrets::default(), true)
                .expect("(a) connect with recovery passphrase (flag)");
            assert!(res3.used_recovery_passphrase && res3.new_daily_key_added);
            assert!(res3.old_daily_key.is_none());

            let state = client.get_state().expect("GetState");
            verify_connected_states(
                client,
                &state,
                &[
                    (&dest1, None, true),
                    (&dest2, Some(kit2_id.as_str()), true),
                    (&dest3, Some(kit3_id.as_str()), false),
                ],
            );
            daemon.stop();
        },
    );
}

fn verify_connected_states(
    client: &KesticClient,
    state: &DaemonStateDto,
    expected: &[(&Destination, Option<&str>, bool)],
) {
    for &(d, expected_kit, expect_described) in expected {
        let summary = state
            .destinations
            .iter()
            .find(|s| s.destination.id == d.id)
            .expect("destination in GetState");
        assert_eq!(
            summary.destination.maintenance.prune,
            MaintenanceEntrySchedule::ManualOnly,
        );
        assert_eq!(
            summary.destination.maintenance.check,
            MaintenanceEntrySchedule::ManualOnly,
        );
        assert!(summary.repository_id.is_some());
        assert_eq!(summary.destination.recovery_kit_key(), expected_kit);
        assert!(summary.next_prune_at_unix.is_none());
        let snaps = client
            .list_destination_snapshots(d.id.as_str())
            .expect("(b) list snapshots");
        if expect_described {
            assert_eq!(snaps.described.len(), 1);
        } else {
            assert_eq!(snaps.unassigned.len(), 1);
        }
    }
}

fn forged_destination(name: &str, repo: &Path) -> Destination {
    let mut forged = local_dest(name, repo);
    forged.read_only = true;
    forged.password_via_env = true;
    forged.secrets.repo_password_ref = "forged-secret-ref".to_string();
    forged.set_active_recovery_kit(
        ActiveRecoveryKit {
            key_id: KeyId::parse("a".repeat(64)).expect("key id"),
            created: Some("2026-12-01 09:00:00".to_string()),
            owner: Some(KeyOwner::new("u", "h").expect("owner")),
        },
        Some(PendingKeyRemoval {
            key_id: KeyId::parse("b".repeat(64)).expect("key id"),
            owner: KeyOwner::new("u", "h").expect("owner"),
            created: "2026-12-01 09:00:00".to_string(),
        }),
    );
    forged
}

/// AC-M6-06-1: Concurrent `ConnectDestination` calls on the same repo and racing
/// `AddDestination` vs `ConnectDestination` calls with the same candidate `dest.id` preserve
/// winner secrets, normalize `dest.secrets`, reject forged fields, and refuse empty names cleanly.
#[test]
fn ac_m6_06_1_connect_concurrent_same_repo_and_dest_id_races() {
    run_isolated_test(
        "ac_m6_06_1_connect_concurrent_same_repo_and_dest_id_races",
        "KESTIC_M6_06_CONC_RACE_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let repo = work.join("repo");
            copy_template_repo_with_passwords(&variant.bin, &repo, &DAILY_PW, Some(&KIT_PW));
            let wrapper = KeyWrapper::create(&work.join("wrap"), &variant.bin);

            let entered = work.join("entered");
            let release = work.join("release");
            let hook = format!(
                "case \" $* \" in\n\
                 \x20 *\" cat \"*)\n\
                 \x20   if [ ! -f {entered} ]; then\n\
                 \x20     touch {entered}\n\
                 \x20     while [ ! -f {release} ]; do sleep 0.05; done\n\
                 \x20   fi ;;\n\
                 esac\n",
                entered = quote_shell(&entered.to_string_lossy()),
                release = quote_shell(&release.to_string_lossy()),
            );
            wrapper.set_marker("hook-any", &hook);

            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts::on_request("C1", &variant.bus_name("S06_CONC"), &wrapper.path),
            );
            let bus = daemon.bus_name.clone();
            let forged = forged_destination("Concurrent", &repo);
            let (forged_a, forged_b) = (forged.clone(), forged.clone());
            let (bus_a, bus_b) = (bus.clone(), bus.clone());

            let t1 = std::thread::spawn(move || {
                let c = KesticClient::connect(&bus_a, KESTIC_OBJECT_PATH).expect("client A");
                c.connect_destination(&forged_a, &DAILY_PW, &BackendSecrets::default(), false)
            });
            wait_until_within(TIMEOUT, "first connect enters restic", || entered.exists());
            let t2 = std::thread::spawn(move || {
                let c = KesticClient::connect(&bus_b, KESTIC_OBJECT_PATH).expect("client B");
                c.connect_destination(&forged_b, &DAILY_PW, &BackendSecrets::default(), false)
            });
            wait_until_within(TIMEOUT, "second connect enters restic", || {
                wrapper
                    .calls()
                    .iter()
                    .filter(|c| c.contains(" cat "))
                    .count()
                    >= 2
            });
            fs::write(&release, b"").expect("release barrier");
            wrapper.clear_marker("hook-any");

            let (winner, loser_err) =
                match (t1.join().expect("thread 1"), t2.join().expect("thread 2")) {
                    (Ok(ok), Err(e)) | (Err(e), Ok(ok)) => (ok, e),
                    other => panic!(
                        "expected one win and one DuplicateLocation, got ({:?}, {:?})",
                        other
                            .0
                            .as_ref()
                            .map(|r| &r.destination_id)
                            .map_err(dbus_error_kind),
                        other
                            .1
                            .as_ref()
                            .map(|r| &r.destination_id)
                            .map_err(dbus_error_kind),
                    ),
                };
            assert_dbus_error_name(&loser_err, "net.daester.Kestic.Error.DuplicateLocation");

            let cfg = load_test_config(&daemon.config_path).expect("config");
            assert_eq!(cfg.destinations.len(), 1);
            let saved = &cfg.destinations[0];
            assert!(!saved.read_only && !saved.password_via_env && saved.recovery_kit.is_none());
            assert_eq!(
                saved.secrets.repo_password_ref,
                format!("kestic:dest:{}:repo", saved.id.as_str()),
            );
            assert_eq!(
                stored_repo_password(saved.id.as_str()).as_deref(),
                Some(DAILY_PW.as_str()),
            );
            let snaps = daemon
                .client
                .list_destination_snapshots(&winner.destination_id)
                .expect("list snapshots");
            assert!(snaps.error_kind.is_none());

            verify_add_and_connect_id_race(&daemon.client, &bus, &wrapper, &work, &variant.bin);

            let mut bad_dest = forged;
            bad_dest.name.clear();
            let bad_err = daemon
                .client
                .add_destination(&bad_dest, "connect", &DAILY_PW, &BackendSecrets::default())
                .expect_err("empty destination name refused without deadlock");
            assert_dbus_error_name(&bad_err, "net.daester.Kestic.Error.InvalidInput");
            daemon.stop();
        },
    );
}

fn verify_add_and_connect_id_race(
    client: &KesticClient,
    bus: &str,
    wrapper: &KeyWrapper,
    work: &Path,
    bin: &Path,
) {
    let repo_add = work.join("repo-race-add");
    let repo_conn = work.join("repo-race-conn");
    copy_template_repo_with_passwords(bin, &repo_add, &DAILY_PW, None);
    copy_template_repo_with_passwords(bin, &repo_conn, &DAILY_PW, Some(&KIT_PW));

    let add_entered = work.join("race-add-entered");
    let add_release = work.join("race-add-release");
    let hook = format!(
        "case \" $* \" in\n\
         \x20 *\" cat \"*)\n\
         \x20   if [ ! -f {e} ]; then\n\
         \x20     touch {e}\n\
         \x20     while [ ! -f {r} ]; do sleep 0.05; done\n\
         \x20   fi ;;\n\
         esac\n",
        e = quote_shell(&add_entered.to_string_lossy()),
        r = quote_shell(&add_release.to_string_lossy()),
    );
    wrapper.set_marker("hook-any", &hook);

    let shared_cand = local_dest("RaceAdd", &repo_add);
    let mut dest_conn = local_dest("RaceConn", &repo_conn);
    dest_conn.id = shared_cand.id.clone();

    let bus_a = bus.to_string();
    let t_add = std::thread::spawn(move || {
        let c = KesticClient::connect(&bus_a, KESTIC_OBJECT_PATH).expect("client add");
        c.add_destination(
            &shared_cand,
            "connect",
            &DAILY_PW,
            &BackendSecrets::default(),
        )
    });
    wait_until_within(TIMEOUT, "AddDestination enters restic", || {
        add_entered.exists()
    });
    let res_conn = client
        .connect_destination(&dest_conn, &DAILY_PW, &BackendSecrets::default(), false)
        .expect("ConnectDestination succeeds with distinct ID");
    fs::write(&add_release, b"").expect("release AddDestination");
    wrapper.clear_marker("hook-any");
    let added_id = t_add.join().expect("join add").expect("AddDestination ok");
    assert_ne!(added_id, res_conn.destination_id);
    assert_eq!(
        stored_repo_password(&added_id).as_deref(),
        Some(DAILY_PW.as_str())
    );
    assert_eq!(
        stored_repo_password(&res_conn.destination_id).as_deref(),
        Some(DAILY_PW.as_str())
    );
    client.remove_destination(&added_id).expect("rm add");
    client
        .remove_destination(&res_conn.destination_id)
        .expect("rm conn");
}

/// AC-M6-06-1 & AC-M6-06-2: Wrong passphrase saves nothing; recovery connect clears forged
/// `recovery_kit_pending_removal`, while `UpdateDestination` preserves `read_only` and
/// `password_via_env` on `"connect"` and resets them on `"init"`.
#[test]
fn ac_m6_06_1_and_2_wrong_passphrase_and_forged_flag_guards() {
    run_isolated_test(
        "ac_m6_06_1_and_2_wrong_passphrase_and_forged_flag_guards",
        "KESTIC_M6_06_FLAG_GUARD_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let repo = work.join("repo");
            copy_template_repo_with_passwords(&variant.bin, &repo, &DAILY_PW, Some(&KIT_PW));

            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts::on_request("FG", &variant.bus_name("S06_FLAG1"), &variant.bin),
            );
            let wrong_dest = local_dest("WrongPwRepo", &repo);
            let wrong_pw = format!("{}-wrong", strong_password());
            let err = daemon
                .client
                .connect_destination(&wrong_dest, &wrong_pw, &BackendSecrets::default(), true)
                .expect_err("(a) wrong passphrase refused");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.WrongPassword");
            assert!(
                ServiceErrorCode::WrongPassword
                    .message()
                    .msgid
                    .to_lowercase()
                    .contains("password")
            );
            assert!(
                daemon
                    .client
                    .get_state()
                    .expect("GetState")
                    .destinations
                    .is_empty()
            );
            assert!(
                load_test_config(&daemon.config_path)
                    .expect("config")
                    .destinations
                    .is_empty()
            );
            assert_eq!(stored_repo_password(wrong_dest.id.as_str()), None);

            let repo_rec = work.join("repo-forged-rec");
            let tpl_rec = copy_template_repo_with_passwords(
                &variant.bin,
                &repo_rec,
                &DAILY_PW,
                Some(&KIT_PW),
            );
            let rec_kit = tpl_rec.kit_key_id.expect("rec kit");
            let forged_rec = forged_destination("ForgedRec", &repo_rec);
            let res_rec = daemon
                .client
                .connect_destination(&forged_rec, &KIT_PW, &BackendSecrets::default(), true)
                .expect("forged recovery connect");
            let cfg = load_test_config(&daemon.config_path).expect("cfg");
            let d_rec = cfg
                .destinations
                .iter()
                .find(|d| d.id.as_str() == res_rec.destination_id)
                .expect("saved rec dest");
            assert_eq!(d_rec.recovery_kit_key(), Some(rec_kit.as_str()));
            assert!(d_rec.pending_kit_removal().is_none());
            daemon
                .client
                .remove_destination(d_rec.id.as_str())
                .expect("rm rec");

            daemon
                .client
                .connect_destination(
                    &local_dest("FlagTarget", &repo),
                    &DAILY_PW,
                    &BackendSecrets::default(),
                    false,
                )
                .expect("connect target");
            let config_path = daemon.config_path.clone();
            daemon.stop();
            verify_update_destination_flags(
                root,
                &variant.bin,
                &variant.bus_name("S06_FLAG2"),
                repo,
                &config_path,
            );
        },
    );
}

fn verify_update_destination_flags(
    root: &Path,
    bin: &Path,
    bus: &str,
    repo: PathBuf,
    config_path: &Path,
) {
    let mut cfg = load_test_config(config_path).expect("reload config");
    let saved_id = cfg.destinations[0].id.clone();
    cfg.destinations[0].read_only = true;
    cfg.destinations[0].password_via_env = true;
    save_config(config_path, &cfg).expect("save flags");

    let daemon = spawn_test_daemon(
        root,
        TestDaemonOpts {
            set_restic_provider: false,
            ..TestDaemonOpts::on_request("FG", bus, bin)
        },
    );
    let mut edit = load_test_config(&daemon.config_path)
        .expect("config")
        .destinations[0]
        .clone();
    edit.name = "Renamed".to_string();
    edit.read_only = false;
    edit.password_via_env = false;
    let upd = daemon
        .client
        .update_destination_now(&edit, "connect", "", &BackendSecrets::default(), false)
        .expect("UpdateDestination same repo");
    assert_eq!(upd.outcome, DestinationUpdateOutcome::Saved);
    let after_same = load_test_config(&daemon.config_path).expect("cfg");
    let d_same = after_same.destination(&saved_id).expect("dest");
    assert!(d_same.read_only && d_same.password_via_env);

    let mut edit_init = d_same.clone();
    fs::remove_dir_all(&repo).expect("remove old repo");
    fs::create_dir_all(&repo).expect("recreate empty dir");
    edit_init.kind = DestinationKind::Local { path: repo };
    let upd_init = daemon
        .client
        .update_destination_now(
            &edit_init,
            "init",
            &DAILY_PW,
            &BackendSecrets::default(),
            true,
        )
        .expect("UpdateDestination init");
    assert_eq!(upd_init.outcome, DestinationUpdateOutcome::Saved);
    let after_init = load_test_config(&daemon.config_path).expect("cfg");
    let d_init = after_init.destination(&saved_id).expect("dest");
    assert!(!d_init.read_only && !d_init.password_via_env);
    daemon.stop();
}

/// AC-M6-06-3: Recovery passphrase adds a new rule-conforming everyday key, stores ONLY that
/// key in Secret Service, keeps recovery passphrase out of config/state, and still opens repo
/// (dual-version 0.18.0 + latest).
#[test]
fn ac_m6_06_3_recovery_passphrase_adds_new_daily_key_and_never_stores_passphrase() {
    run_isolated_test_with_keyring(
        "ac_m6_06_3_recovery_passphrase_adds_new_daily_key_and_never_stores_passphrase",
        "KESTIC_M6_06_3_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::KeyList) {
                let label = variant.label;
                let sub = variant.sub("S06_3");
                let work = root.join(&sub).join("work");
                let repo = work.join("repo");
                let src = small_tree(&work);
                let (_, kit_id) =
                    seed_repo_with_meta(&variant.bin, &repo, &src, "cccc3333", false, &work);

                let wrapper = KeyWrapper::create(&work.join("wrap"), &variant.bin);
                let daemon = spawn_test_daemon(
                    root,
                    TestDaemonOpts::on_request(&sub, &variant.bus_name("S06_3"), &wrapper.path),
                );
                let dest = local_dest("RecConnect", &repo);
                let res = daemon
                    .client
                    .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                    .unwrap_or_else(|e| panic!("{label}: connect failed: {}", dbus_error_kind(&e)));

                assert!(res.used_recovery_passphrase && res.new_daily_key_added);
                assert!(wrapper.calls().iter().any(|c| c.contains("key add")));

                let stored = stored_repo_password(dest.id.as_str()).expect("stored pw");
                assert_ne!(stored, *KIT_PW);
                assert_ne!(stored, *DAILY_PW);
                assert!(is_acceptable_password(&stored));
                assert!(
                    restic_direct(&variant.bin, &repo, &stored, &["snapshots"], &work)
                        .status
                        .success(),
                );

                let cfg_text = fs::read_to_string(&daemon.config_path).expect("read config");
                assert_no_secret(&cfg_text, &KIT_PW, &format!("{label}: config"));
                let state = daemon.client.get_state().expect("GetState");
                assert_no_secret(
                    &serde_json::to_string(&state).unwrap(),
                    &KIT_PW,
                    &format!("{label}: GetState"),
                );

                assert_eq!(
                    restic_direct(&variant.bin, &repo, &KIT_PW, &["snapshots"], &work)
                        .status
                        .code(),
                    Some(0),
                );
                let saved = load_test_config(&daemon.config_path)
                    .expect("config")
                    .destination(&dest.id)
                    .cloned()
                    .expect("saved dest");
                assert_eq!(saved.recovery_kit_key(), Some(kit_id.as_str()));
                daemon.stop();
            }
        },
    );
}

/// AC-M6-06-3 (security): `--password-file` / `--new-password-file` under
/// `$XDG_RUNTIME_DIR/kestic/pw/` have mode 0600, no secrets in cmdline/environ, and are deleted
/// after completion; 0777 `$XDG_RUNTIME_DIR` refuses before `key add`.
#[test]
fn ac_m6_06_3_pw_files_and_runtime_dir_guards() {
    run_isolated_test(
        "ac_m6_06_3_pw_files_and_runtime_dir_guards",
        "KESTIC_M6_06_3_PWFILES_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let server = RestServerGuard::start_with_auth(&work.join("rest-data"));
            let repo_url = format!("{}/s06-rest", server.url);
            let server_user = server.auth().expect("auth").0;
            let backend = BackendSecrets::rest(server.password());
            copy_template_repo_with_passwords(
                &variant.bin,
                &server.repo_dir().join("s06-rest"),
                &DAILY_PW,
                Some(&KIT_PW),
            );

            let wrapper = KeyWrapper::create(&work.join("wrap"), &variant.bin);
            let perm_log = work.join("perm.log");
            let env_leak_log = work.join("env-leak.log");
            let inspect_hook = format!(
                "for arg in \"$@\"; do\n\
                 \x20 case \"$prev\" in\n\
                 \x20   --password-file|--new-password-file)\n\
                 \x20     mode=$(stat -c '%a:%u' \"$arg\" 2>/dev/null || echo missing)\n\
                 \x20     printf '%s %s %s\\n' \"$prev\" \"$arg\" \"$mode\" >> {perm_log}\n\
                 \x20     ;;\n\
                 \x20 esac\n\
                 \x20 prev=\"$arg\"\n\
                 done\n\
                 tr '\\0' '\\n' < /proc/$$/cmdline >> {env_leak_log}\n\
                 printf 'ENV_PASS=%s\\n' \"${{RESTIC_PASSWORD:-}}\" >> {env_leak_log}\n",
                perm_log = quote_shell(&perm_log.to_string_lossy()),
                env_leak_log = quote_shell(&env_leak_log.to_string_lossy()),
            );
            wrapper.set_marker("hook-any", &inspect_hook);

            let runtime_dir =
                PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR"));
            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts::on_request("PW", &variant.bus_name("S06_PW"), &wrapper.path),
            );
            let rest_dest = Destination::new(
                "AuthRest",
                DestinationKind::Rest {
                    url: repo_url,
                    username: Some(server_user.to_string()),
                },
            )
            .expect("rest dest");
            fs::set_permissions(&runtime_dir, fs::Permissions::from_mode(0o777)).expect("0777");
            let rt_err = daemon
                .client
                .connect_destination(&rest_dest, &KIT_PW, &backend, true)
                .expect_err("0777 runtime dir refused");
            fs::set_permissions(&runtime_dir, fs::Permissions::from_mode(0o700)).expect("0700");
            assert_dbus_error_name(&rt_err, "net.daester.Kestic.Error.KeyFlowFailed");
            assert!(!wrapper.calls().iter().any(|c| c.contains("key add")));

            let ok_res = daemon
                .client
                .connect_destination(&rest_dest, &KIT_PW, &backend, true)
                .expect("authenticated REST connect succeeds");
            assert!(ok_res.new_daily_key_added);
            let perms = fs::read_to_string(&perm_log).expect("perm log");
            assert!(perms.contains("--password-file") && perms.contains("--new-password-file"));
            for line in perms.lines() {
                let parts: Vec<&str> = line.split_whitespace().collect();
                assert_eq!(parts.len(), 3);
                assert!(parts[2].starts_with("600:"));
                assert!(!Path::new(parts[1]).exists());
            }
            assert_no_secret(
                &fs::read_to_string(&env_leak_log).expect("env"),
                &KIT_PW,
                "env",
            );
            daemon.stop();
        },
    );
}

/// AC-M6-06-3 (redaction & rollback): stderr secrets are redacted from errors, and `persist_config`
/// failure rolls back the added key, repo/backend secrets, and config.
#[test]
fn ac_m6_06_3_redaction_and_persist_config_rollback() {
    run_isolated_test(
        "ac_m6_06_3_redaction_and_persist_config_rollback",
        "KESTIC_M6_06_3_RB_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let server = RestServerGuard::start_with_auth(&work.join("rest-data"));
            let repo_url = format!("{}/s06-rest", server.url);
            let restic_repo = format!("rest:{repo_url}");
            let server_user = server.auth().expect("auth").0;
            let backend = BackendSecrets::rest(server.password());
            copy_template_repo_with_passwords(
                &variant.bin,
                &server.repo_dir().join("s06-rest"),
                &DAILY_PW,
                Some(&KIT_PW),
            );

            let wrapper = KeyWrapper::create(&work.join("wrap"), &variant.bin);
            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts::on_request("RB", &variant.bus_name("S06_RB"), &wrapper.path),
            );
            let rest_dest = Destination::new(
                "AuthRest",
                DestinationKind::Rest {
                    url: repo_url,
                    username: Some(server_user.to_string()),
                },
            )
            .expect("rest dest");

            let leak_hook = format!(
                "printf 'leaked %s %s %s\\n' {} {} {} >&2; exit 1\n",
                quote_shell(&KIT_PW),
                quote_shell(server.password()),
                quote_shell(&DAILY_PW)
            );
            wrapper.set_marker("hook-add", &leak_hook);
            let err_red = daemon
                .client
                .connect_destination(&rest_dest, &KIT_PW, &backend, true)
                .expect_err("injected add failure");
            assert_no_secret(&err_red.to_string(), server.password(), "error text");
            assert_no_secret(&err_red.to_string(), &KIT_PW, "error text kit");
            wrapper.clear_marker("hook-add");

            let cfg_dir = daemon.config_path.parent().expect("cfg dir").to_path_buf();
            fs::create_dir_all(&cfg_dir).expect("mkdir cfg dir");
            let lock_cfg_hook = format!(
                "case \" $* \" in\n\
                 \x20 *\" snapshots \"*\" --latest \"*) chmod 0500 {cfg_dir} ;;\n\
                 esac\n",
                cfg_dir = quote_shell(&cfg_dir.to_string_lossy()),
            );
            wrapper.set_marker("hook-snaps", &lock_cfg_hook);
            let rb_err = daemon
                .client
                .connect_destination(&rest_dest, &KIT_PW, &backend, true)
                .expect_err("persist_config failure triggers rollback");
            let _ = fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o700));
            wrapper.clear_marker("hook-snaps");

            assert!(
                load_test_config(&daemon.config_path)
                    .expect("valid config")
                    .destinations
                    .is_empty(),
                "no destination saved after rollback: {rb_err}"
            );
            assert_eq!(stored_repo_password(rest_dest.id.as_str()), None);
            assert_eq!(
                isolated_secret_store()
                    .get_secret(&rest_dest.id, &SecretKind::Rest)
                    .expect("get rest secret"),
                None,
            );
            let keys_after_rb = Command::new(&variant.bin)
                .args(["-r", &restic_repo, "key", "list", "--json"])
                .env("RESTIC_PASSWORD", &*KIT_PW)
                .env("RESTIC_CACHE_DIR", work.join("cache"))
                .envs([
                    ("RESTIC_REST_USERNAME", server_user),
                    ("RESTIC_REST_PASSWORD", server.password()),
                ])
                .output()
                .expect("key list");
            let parsed_after_rb =
                KeyList::parse(&String::from_utf8_lossy(&keys_after_rb.stdout)).expect("key list");
            assert_eq!(parsed_after_rb.entries().len(), 2);
            daemon.stop();
        },
    );
}

/// AC-M6-06-5: Given B connected (auto-detected) and adopted `b1` from A, restoring a file from
/// A's snapshot into a new folder yields identical content and `kestic-meta:b2` reflects B's new
/// key IDs.
#[test]
fn ac_m6_06_5_connected_and_adopted_backup_restores_identical_file() {
    run_isolated_test(
        "ac_m6_06_5_connected_and_adopted_backup_restores_identical_file",
        "KESTIC_M6_06_5_INNER",
        |root| {
            let variant = latest_variant();
            let rig_a = DaemonRig::start(root, &variant, "A5", START, |o| {
                o.enable_meta_snapshots = true;
            });
            let fx = add_local_backup(
                &rig_a.daemon.client,
                &variant.bin,
                root,
                &rig_a.sub,
                "Docs",
                |_| {},
            );
            wait_daemon_idle(&rig_a.daemon.client, "A initial metadata snapshot settled");
            let act_a = rig_a
                .daemon
                .client
                .activate_kit(fx.dest.id.as_str(), &KIT_PW, "");
            assert!(matches!(act_a, KitActivation::Active));
            wait_daemon_idle(&rig_a.daemon.client, "A post-kit metadata snapshot settled");
            let run_a = rig_a
                .daemon
                .client
                .start_backup(fx.backup.id.as_str())
                .expect("backup A");
            assert_eq!(
                wait_run_status(&rig_a.daemon.client, &run_a, TIMEOUT),
                RunStatus::Ok
            );
            wait_daemon_idle(
                &rig_a.daemon.client,
                "A post-backup metadata recheck settled",
            );
            wait_until_within(TIMEOUT, "A writes meta snapshot", || {
                let out = restic_repo_cmd(
                    &variant.bin,
                    &fx.repo_dir,
                    &fx.password,
                    &root.join("cache-a"),
                )
                .args([
                    "snapshots",
                    "--json",
                    "--no-lock",
                    "--tag",
                    &fx.backup.meta_tag(),
                ])
                .output()
                .expect("snaps");
                String::from_utf8_lossy(&out.stdout).contains(&fx.backup.meta_tag())
            });
            let expected_bytes = fs::read(fx.src_dir.join("data.txt")).expect("source file");
            let kit_id = load_test_config(&rig_a.daemon.config_path)
                .expect("cfg A")
                .destination(&fx.dest.id)
                .expect("dest A")
                .recovery_kit_key()
                .map(str::to_owned)
                .expect("kit id");
            rig_a.daemon.stop();

            let rig_b = DaemonRig::start(root, &variant, "B5", START, |o| {
                o.enable_meta_snapshots = true;
            });
            let dest_b = local_dest("RestoredRepo", &fx.repo_dir);
            let res_b = rig_b
                .daemon
                .client
                .connect_destination(&dest_b, &KIT_PW, &BackendSecrets::default(), false)
                .expect("B connects via recovery passphrase auto-detect");
            assert!(res_b.used_recovery_passphrase && res_b.new_daily_key_added);

            let adopt_run = rig_b
                .daemon
                .client
                .adopt_backups(dest_b.id.as_str(), &[fx.backup.id.as_str()])
                .expect("AdoptBackups");
            assert_eq!(
                wait_run_status(&rig_b.daemon.client, &adopt_run, TIMEOUT),
                RunStatus::Ok
            );
            let state_b = rig_b.daemon.client.get_state().expect("GetState B");
            let b2 = state_b.backups[0].backup.clone();
            assert_ne!(b2.id, fx.backup.id);

            let b_pw = stored_repo_password(dest_b.id.as_str()).expect("B daily password");
            let b_keys = repo_keys(&variant.bin, &fx.repo_dir, &b_pw, &root.join("cache-b"));
            let b2_meta_raw = restic_direct(
                &variant.bin,
                &fx.repo_dir,
                &b_pw,
                &[
                    "dump",
                    "--no-lock",
                    "--tag",
                    &b2.meta_tag(),
                    "latest",
                    "kestic-meta.json",
                ],
                &root.join("cache-b"),
            );
            assert!(b2_meta_raw.status.success(), "dump kestic-meta:b2");
            let b2_doc = parse_meta_document(&b2_meta_raw.stdout, &b2.id).expect("parse meta b2");
            assert_eq!(
                b2_doc.keys.daily_key_id.as_ref().map(KeyId::as_str),
                Some(b_keys.current().id.as_str()),
            );
            assert_eq!(
                b2_doc.keys.recovery_key_id.as_ref().map(KeyId::as_str),
                Some(kit_id.as_str()),
            );

            let snaps_b = rig_b
                .daemon
                .client
                .list_backup_snapshots(b2.id.as_str())
                .expect("list backup snapshots");
            let snap_id = snaps_b.current_snapshots[0].id.clone();
            let restore_dir = root.join("B5-restored");
            let restore_run = rig_b
                .daemon
                .client
                .start_restore(&RestoreRequest {
                    destination_id: dest_b.id.as_str().to_string(),
                    snapshot_id: snap_id,
                    selection: Vec::new(),
                    target: RestoreTarget::NewFolder {
                        dir: restore_dir.to_string_lossy().into_owned(),
                    },
                    overwrite: RestoreOverwrite::Never,
                    preview_id: None,
                })
                .expect("StartRestore");
            assert_eq!(
                wait_run_status(&rig_b.daemon.client, &restore_run, TIMEOUT),
                RunStatus::Ok
            );
            assert_eq!(
                fs::read(restore_dir.join("data.txt")).expect("read restored file"),
                expected_bytes,
            );
            rig_b.daemon.stop();
        },
    );
}
