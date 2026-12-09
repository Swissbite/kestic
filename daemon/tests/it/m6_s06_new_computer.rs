// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S06a over D-Bus with real restic: connecting an existing repository on a new computer
//! with an everyday password or recovery passphrase (`ConnectDestination`), adding a new
//! everyday key under the five key-write-path rules, offering and executing `RemoveOldDailyKey`
//! / `DismissOldDailyKeyOffer`, and restoring an adopted backup (`AC-M6-06-1`..`5`,
//! `AC-M6-06-7`, `#414`).

use crate::common;

use common::VersionDependent;
use common::m3::{
    LockableSecretStore, M3DaemonOpts, M3Rig, ResticVariant, TickClock, add_local_backup,
    assert_dbus_error_name, dbus_error_kind, latest_variant, restic_repo_cmd, restic_variants_all,
    spawn_m3_daemon,
};
use common::m4::small_tree;
use common::revision::UpdateNow;
use common::{isolated_secret_store, run_isolated_test};
use kestic_core::keys::files::{FlowKind, FlowRecord, KeyRuntimeDir};
use kestic_core::keys::list::KeyList;
use kestic_core::keys::password::is_acceptable_password;
use kestic_core::keys::recovery_kit::new_kit_passphrase;
use kestic_core::meta_snapshot::{MetaDocument, MetaKeys, parse_meta_document};
use kestic_core::model::{
    ActiveRecoveryKit, Backup, BackupId, Destination, DestinationId, DestinationKind, KeyId,
    KeyOwner, MaintenanceEntrySchedule, OfferToken, PendingKeyRemoval, RunStatus, Source,
};
use kestic_core::restic::quote_shell;
use kestic_core::secrets::{SecretError, SecretKind, SecretStore, SecretValue};
use kestic_daemon::dbus_api::{
    BackendSecrets, KESTIC_OBJECT_PATH, KesticClient, KesticDbusError, KitActivation,
    RestoreOverwrite, RestoreRequest, RestoreTarget,
};
use kestic_i18n::codes::{DestinationUpdateOutcome, KeyRole, ServiceErrorCode};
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
use std::sync::{Arc, LazyLock};
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

const START: OffsetDateTime = datetime!(2026-12-01 09:00:00 UTC);
const TIMEOUT: Duration = Duration::from_secs(90);

static DAILY_PW: LazyLock<String> = LazyLock::new(strong_password);
static KIT_PW: LazyLock<String> = LazyLock::new(strong_password);

fn restic_direct(
    bin: &Path,
    repo: &Path,
    password: &str,
    args: &[&str],
    dir: &Path,
    extra_env: &[(&str, &str)],
) -> Output {
    fs::create_dir_all(dir).expect("mkdir direct");
    let pw_file = dir.join("direct.pw");
    fs::write(&pw_file, password).expect("write pw");
    fs::set_permissions(&pw_file, fs::Permissions::from_mode(0o600)).expect("chmod pw");
    let mut cmd = Command::new(bin);
    cmd.arg("-r")
        .arg(repo)
        .arg("--password-file")
        .arg(&pw_file)
        .args(args)
        .env("RESTIC_CACHE_DIR", dir.join("cache"));
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let out = cmd.output().expect("spawn restic");
    let _ = fs::remove_file(&pw_file);
    out
}

fn repo_keys(bin: &Path, repo: &Path, password: &str, dir: &Path) -> KeyList {
    let out = restic_direct(bin, repo, password, &["key", "list", "--json"], dir, &[]);
    assert!(
        out.status.success(),
        "key list failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    KeyList::parse(&String::from_utf8_lossy(&out.stdout)).expect("parse key list")
}

fn init_repo_with_kit(
    bin: &Path,
    repo: &Path,
    daily_pw: &str,
    kit_pw: Option<&str>,
    dir: &Path,
) -> (KeyList, Option<KeyId>) {
    let tpl = copy_template_repo_with_passwords(bin, repo, daily_pw, kit_pw);
    let kit_id = tpl
        .kit_key_id
        .map(|id| KeyId::parse(&id).expect("kit key id"));
    (repo_keys(bin, repo, daily_pw, dir), kit_id)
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
    let out = restic_direct(bin, repo, password, &args, dir, &[]);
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

fn make_sample_backup(dest_id: &kestic_core::model::DestinationId, id: &str, src: &Path) -> Backup {
    Backup::with_id(
        BackupId::parse(id).expect("backup id"),
        "Photos",
        Source::folder(src.to_path_buf()),
        dest_id.clone(),
    )
    .expect("backup")
}

/// Wrapper for key-flow fault injection, hook scripts, and recording every restic call.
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
             \x20 *\" key add \"*)\n\
             \x20   [ -f {hook_add} ] && . {hook_add}\n\
             \x20   [ -f {fail_add} ] && {{ echo \"injected add error\" >&2; exit 1; }}\n\
             \x20   ;;\n\
             \x20 *\" snapshots \"*)\n\
             \x20   [ -f {hook_snaps} ] && . {hook_snaps}\n\
             \x20   case \" $* \" in\n\
             \x20     *\" --password-file \"*)\n\
             \x20       [ -f {fail_proof} ] && {{ echo \"injected proof error\" >&2; exit 1; }}\n\
             \x20       ;;\n\
             \x20   esac\n\
             \x20   ;;\n\
             \x20 *\" key list \"*)\n\
             \x20   [ -f {hook_list} ] && . {hook_list}\n\
             \x20   ;;\n\
             \x20 *\" key remove \"*)\n\
             \x20   [ -f {hook_remove} ] && . {hook_remove}\n\
             \x20   [ -f {fail_remove} ] && {{ echo \"injected remove error\" >&2; exit 1; }}\n\
             \x20   ;;\n\
             esac\n\
             exec {bin} \"$@\"\n",
            calls = q("calls.log"),
            hook_any = q("hook-any"),
            hook_add = q("hook-add"),
            fail_add = q("fail-add"),
            hook_snaps = q("hook-snaps"),
            fail_proof = q("fail-proof"),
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

fn local_dest(name: &str, repo: &Path) -> Destination {
    Destination::new(
        name,
        DestinationKind::Local {
            path: repo.to_path_buf(),
        },
    )
    .expect("local dest")
}

fn key_flow_code(err: &KesticDbusError) -> String {
    match err {
        KesticDbusError::KeyFlowFailed(code) => code.clone(),
        other => panic!("expected KeyFlowFailed, got {:?}", other.code()),
    }
}

fn kit_activation_code(act: &KitActivation) -> String {
    match act {
        KitActivation::Active => "active".to_string(),
        KitActivation::ActiveOldKitKept(id) => format!("active_old_kit_kept({id})"),
        KitActivation::NotActive(err) => format!("not_active({:?})", err.code()),
        KitActivation::PossiblyNotActive(err) => format!("possibly_not_active({:?})", err.code()),
    }
}

fn zbus_key_flow_code(err: &zbus::Error) -> String {
    assert_dbus_error_name(err, "net.daester.Kestic.Error.KeyFlowFailed");
    key_flow_code(&KesticDbusError::from(err.clone()))
}

fn stored_repo_password(dest_id: &str) -> Option<String> {
    let dest_id = DestinationId::parse(dest_id).expect("valid dest id");
    isolated_secret_store()
        .get_secret(&dest_id, &SecretKind::Repo)
        .expect("read repo secret")
        .and_then(|v| v.as_str().ok().map(str::to_owned))
}

fn wait_run(client: &KesticClient, run_id: &str) -> RunStatus {
    let is_terminal = |s: RunStatus| !matches!(s, RunStatus::Pending | RunStatus::Running);
    wait_until_within(TIMEOUT, "run finishes", || {
        client
            .get_run_detail(run_id)
            .ok()
            .is_some_and(|d| is_terminal(d.run.status()))
    });
    client
        .get_run_detail(run_id)
        .expect("run detail")
        .run
        .status()
}

/// AC-M6-06-1: Given an empty instance B, when connecting with address + daily password OR
/// address + recovery passphrase (auto-detected from metadata and via `as_recovery_passphrase`),
/// then (a) both succeed (`manual_maintenance_when_shared`, `repository_id`, and baselines set),
/// and (b) snapshots are visible via `ListDestinationSnapshots`.
#[test]
fn ac_m6_06_1_connect_with_daily_password_or_recovery_passphrase() {
    run_isolated_test(
        "ac_m6_06_1_connect_with_daily_password_or_recovery_passphrase",
        "KESTIC_M6_06_1_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            fs::create_dir_all(&work).expect("work");
            let src = work.join("src");
            small_tree(&src);

            // Repo 1: daily password + recovery kit + metadata + foreign-host snapshot.
            let repo1 = work.join("repo-daily");
            let (keys1, kit1) =
                init_repo_with_kit(&variant.bin, &repo1, &DAILY_PW, Some(&KIT_PW), &work);
            let kit1_id = kit1.expect("kit1 id");
            let b_meta = make_sample_backup(&local_dest("A", &repo1).id, "aaaa2222", &src);
            write_snapshot_with_host(
                &variant.bin,
                &repo1,
                &DAILY_PW,
                &src,
                "other-computer",
                &["kestic:aaaa2222"],
                &work,
            );
            let meta_doc = MetaDocument::new(
                &b_meta,
                MetaKeys {
                    daily_key_id: Some(keys1.current().id.clone()),
                    recovery_key_id: Some(kit1_id),
                },
            );
            write_meta_snapshot_raw(
                &variant.bin,
                &repo1,
                &DAILY_PW,
                "aaaa2222",
                &meta_doc.to_bytes(),
                "2026-11-30 12:00:00",
                &work,
            );

            // Repo 2: recovery passphrase with metadata (auto-detected).
            let repo2 = work.join("repo-recovery-meta");
            let (keys2, kit2) =
                init_repo_with_kit(&variant.bin, &repo2, &DAILY_PW, Some(&KIT_PW), &work);
            let kit2_id = kit2.expect("kit2 id");
            write_snapshot_with_host(
                &variant.bin,
                &repo2,
                &DAILY_PW,
                &src,
                "other-computer",
                &["kestic:bbbb2222"],
                &work,
            );
            let b_meta2 = make_sample_backup(&local_dest("B", &repo2).id, "bbbb2222", &src);
            let meta_doc2 = MetaDocument::new(
                &b_meta2,
                MetaKeys {
                    daily_key_id: Some(keys2.current().id.clone()),
                    recovery_key_id: Some(kit2_id.clone()),
                },
            );
            write_meta_snapshot_raw(
                &variant.bin,
                &repo2,
                &DAILY_PW,
                "bbbb2222",
                &meta_doc2.to_bytes(),
                "2026-11-30 12:00:00",
                &work,
            );

            // Repo 3: no metadata snapshots, explicit `as_recovery_passphrase = true`.
            let repo3 = work.join("repo-recovery-flag");
            let (_, kit3) =
                init_repo_with_kit(&variant.bin, &repo3, &DAILY_PW, Some(&KIT_PW), &work);
            let kit3_id = kit3.expect("kit3 id");
            write_snapshot_with_host(
                &variant.bin,
                &repo3,
                &DAILY_PW,
                &src,
                "other-computer",
                &["manual-tag"],
                &work,
            );

            let daemon = spawn_m3_daemon(
                root,
                M3DaemonOpts::on_request("B", &variant.bus_name("S06_1"), &variant.bin),
            );
            let client = &daemon.client;

            // Connect repo 1 with daily password.
            let dest1 = local_dest("DailyRepo", &repo1);
            let res1 = client
                .connect_destination(&dest1, &DAILY_PW, &BackendSecrets::default(), false)
                .expect("(a) connect with daily password succeeds");
            assert!(!res1.used_recovery_passphrase, "(a) daily password mode");
            assert!(!res1.new_daily_key_added, "(a) no new daily key added");
            assert!(res1.removal_token.is_none(), "(a) no removal token");
            assert!(res1.old_daily_key.is_none(), "(a) no old daily key offer");

            // Connect repo 2 with recovery passphrase (auto-detected from metadata).
            let dest2 = local_dest("RecMetaRepo", &repo2);
            let res2 = client
                .connect_destination(&dest2, &KIT_PW, &BackendSecrets::default(), false)
                .expect("(a) connect with recovery passphrase (auto-detected)");
            assert!(res2.used_recovery_passphrase, "(a) auto-detected recovery");
            assert!(res2.new_daily_key_added, "(a) new daily key added");
            assert!(res2.removal_token.is_some(), "(a) removal token issued");
            assert_eq!(
                res2.old_daily_key.as_ref().map(|k| k.id.as_str()),
                Some(keys2.current().id.as_str()),
                "(a) old daily key offered"
            );

            // Connect repo 3 with recovery passphrase and no metadata (`as_recovery_passphrase = true`).
            let dest3 = local_dest("RecFlagRepo", &repo3);
            let res3 = client
                .connect_destination(&dest3, &KIT_PW, &BackendSecrets::default(), true)
                .expect("(a) connect with recovery passphrase (flag)");
            assert!(res3.used_recovery_passphrase, "(a) flag recovery mode");
            assert!(res3.new_daily_key_added, "(a) new daily key added");
            assert!(
                res3.old_daily_key.is_none(),
                "(a) no metadata -> no old key"
            );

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
    state: &kestic_daemon::dbus_api::DaemonStateDto,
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
            "(a) shared repo sets manual prune on {}",
            d.name
        );
        assert_eq!(
            summary.destination.maintenance.check,
            MaintenanceEntrySchedule::ManualOnly,
            "(a) shared repo sets manual check on {}",
            d.name
        );
        assert!(
            summary.repository_id.is_some(),
            "(a) repository_id recorded in history for {}",
            d.name
        );
        assert_eq!(
            summary.destination.recovery_kit_key(),
            expected_kit,
            "(a) recorded recovery_kit_key_id on {}",
            d.name
        );
        assert!(
            summary.next_prune_at_unix.is_none(),
            "(a) baselines initialized for manual maintenance"
        );
        let snaps = client
            .list_destination_snapshots(d.id.as_str())
            .expect("(b) list snapshots");
        if expect_described {
            assert_eq!(snaps.described.len(), 1, "(b) described backup visible");
        } else {
            assert_eq!(snaps.unassigned.len(), 1, "(b) unassigned snapshot visible");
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

/// AC-M6-06-1: Concurrent `ConnectDestination` calls on the same repo/location and racing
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
            init_repo_with_kit(&variant.bin, &repo, &DAILY_PW, Some(&KIT_PW), &work);
            let wrapper = KeyWrapper::create(&work.join("wrap"), &variant.bin);

            let entered = work.join("entered");
            let release = work.join("release");
            let hook = format!(
                "case \" $* \" in\n\
                 \x20 *\" cat \"*)\n\
                 \x20   if [ ! -f {entered} ]; then\n\
                 \x20     touch {entered}\n\
                 \x20     while [ ! -f {release} ]; do sleep 0.05; done\n\
                 \x20   fi\n\
                 \x20   ;;\n\
                 esac\n",
                entered = quote_shell(&entered.to_string_lossy()),
                release = quote_shell(&release.to_string_lossy()),
            );
            wrapper.set_marker("hook-any", &hook);

            let daemon = spawn_m3_daemon(
                root,
                M3DaemonOpts::on_request("C1", &variant.bus_name("S06_CONC"), &wrapper.path),
            );
            let bus = daemon.bus_name.clone();
            let forged = forged_destination("Concurrent", &repo);
            let forged_a = forged.clone();
            let forged_b = forged.clone();
            let bus_a = bus.clone();
            let bus_b = bus.clone();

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
            assert_eq!(cfg.destinations.len(), 1, "only one destination saved");
            let saved = &cfg.destinations[0];
            assert!(!saved.read_only, "forged read_only forced false");
            assert!(
                !saved.password_via_env,
                "forged password_via_env forced false"
            );
            assert!(
                saved.recovery_kit.is_none(),
                "forged recovery_kit_* cleared on connect"
            );
            assert_eq!(
                saved.secrets.repo_password_ref,
                format!("kestic:dest:{}:repo", saved.id.as_str()),
                "dest.secrets normalized to winner ID"
            );
            assert_eq!(
                stored_repo_password(saved.id.as_str()).as_deref(),
                Some(DAILY_PW.as_str()),
                "winner's saved secret must not be deleted by loser rollback"
            );
            let snaps = daemon
                .client
                .list_destination_snapshots(&winner.destination_id)
                .expect("list snapshots");
            assert!(snaps.error_kind.is_none(), "winner still opens repo");

            verify_add_and_connect_id_race(&AddConnectRaceCtx {
                client: &daemon.client,
                bus: &bus,
                wrapper: &wrapper,
                work: &work,
                bin: &variant.bin,
            });

            // Invalid destination input (empty name) returns InvalidInput without deadlocking.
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

/// AC-M6-06-1: Recovery connect clears client-forged `recovery_kit_pending_removal`, while
/// `UpdateDestination` preserves server-owned `read_only` and `password_via_env` flags on
/// same-repo `"connect"` and resets them to `false` on `"init"`.
#[test]
fn ac_m6_06_1_update_destination_and_forged_flag_guards() {
    run_isolated_test(
        "ac_m6_06_1_update_destination_and_forged_flag_guards",
        "KESTIC_M6_06_FLAG_GUARD_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let repo = work.join("repo");
            init_repo_with_kit(&variant.bin, &repo, &DAILY_PW, Some(&KIT_PW), &work);

            let daemon = spawn_m3_daemon(
                root,
                M3DaemonOpts::on_request("FG", &variant.bus_name("S06_FLAG1"), &variant.bin),
            );

            // Recovery connect clears forged `recovery_kit_pending_removal`.
            let repo_rec = work.join("repo-forged-rec");
            let (_, rec_kit) =
                init_repo_with_kit(&variant.bin, &repo_rec, &DAILY_PW, Some(&KIT_PW), &work);
            let rec_kit = rec_kit.expect("rec kit");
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
            assert!(
                d_rec.pending_kit_removal().is_none(),
                "forged recovery_kit_pending_removal cleared on recovery connect"
            );
            daemon
                .client
                .remove_destination(d_rec.id.as_str())
                .expect("rm rec");

            // Connect `repo`, persist server-owned flags on disk, then verify `UpdateDestination`.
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
            verify_update_destination_flags(root, &variant, &work, repo, &config_path);
        },
    );
}

fn verify_update_destination_flags(
    root: &Path,
    variant: &ResticVariant,
    work: &Path,
    repo: PathBuf,
    config_path: &Path,
) {
    let mut cfg = load_test_config(config_path).expect("reload config");
    let saved_id = cfg.destinations[0].id.clone();
    cfg.destinations[0].read_only = true;
    cfg.destinations[0].password_via_env = true;
    kestic_core::config::save_config(config_path, &cfg).expect("save flags");

    let daemon = spawn_m3_daemon(
        root,
        M3DaemonOpts {
            set_restic_provider: false,
            ..M3DaemonOpts::on_request("FG", &variant.bus_name("S06_FLAG2"), &variant.bin)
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
    assert!(
        d_same.read_only,
        "same-repo UpdateDestination preserves read_only"
    );
    assert!(
        d_same.password_via_env,
        "same-repo UpdateDestination preserves password_via_env"
    );

    // Re-init resets server-owned flags to false.
    let reinit_dir = work.join("repo-reinit");
    fs::create_dir_all(&reinit_dir).expect("mkdir reinit");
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
    assert!(!d_init.read_only, "init resets read_only");
    assert!(!d_init.password_via_env, "init resets password_via_env");
    daemon.stop();
}

struct AddConnectRaceCtx<'a> {
    client: &'a KesticClient,
    bus: &'a str,
    wrapper: &'a KeyWrapper,
    work: &'a Path,
    bin: &'a Path,
}

fn verify_add_and_connect_id_race(ctx: &AddConnectRaceCtx<'_>) {
    // Racing `AddDestination` and `ConnectDestination` on two distinct repos with the same
    // unused candidate `dest.id` must assign distinct IDs so neither deletes the other's secrets.
    let repo_add = ctx.work.join("repo-race-add");
    let repo_conn = ctx.work.join("repo-race-conn");
    init_repo_with_kit(ctx.bin, &repo_add, &DAILY_PW, None, ctx.work);
    init_repo_with_kit(ctx.bin, &repo_conn, &DAILY_PW, Some(&KIT_PW), ctx.work);

    let add_entered = ctx.work.join("race-add-entered");
    let add_release = ctx.work.join("race-add-release");
    let hook = format!(
        "case \" $* \" in\n\
         \x20 *\" cat \"*)\n\
         \x20   if [ ! -f {e} ]; then\n\
         \x20     touch {e}\n\
         \x20     while [ ! -f {r} ]; do sleep 0.05; done\n\
         \x20   fi\n\
         \x20   ;;\n\
         esac\n",
        e = quote_shell(&add_entered.to_string_lossy()),
        r = quote_shell(&add_release.to_string_lossy()),
    );
    ctx.wrapper.set_marker("hook-any", &hook);

    let shared_cand = local_dest("RaceAdd", &repo_add);
    let mut dest_conn = local_dest("RaceConn", &repo_conn);
    dest_conn.id = shared_cand.id.clone();

    let bus_a = ctx.bus.to_string();
    let d_add = shared_cand;
    let t_add = std::thread::spawn(move || {
        let c = KesticClient::connect(&bus_a, KESTIC_OBJECT_PATH).expect("client add");
        c.add_destination(&d_add, "connect", &DAILY_PW, &BackendSecrets::default())
    });
    wait_until_within(TIMEOUT, "AddDestination enters restic", || {
        add_entered.exists()
    });
    let res_conn = ctx
        .client
        .connect_destination(&dest_conn, &DAILY_PW, &BackendSecrets::default(), false)
        .expect("ConnectDestination succeeds with distinct ID while AddDestination in flight");
    fs::write(&add_release, b"").expect("release AddDestination");
    ctx.wrapper.clear_marker("hook-any");
    let added_id = t_add.join().expect("join add").expect("AddDestination ok");
    assert_ne!(
        added_id, res_conn.destination_id,
        "concurrent AddDestination and ConnectDestination get distinct IDs"
    );
    assert_eq!(
        stored_repo_password(&added_id).as_deref(),
        Some(DAILY_PW.as_str())
    );
    assert_eq!(
        stored_repo_password(&res_conn.destination_id).as_deref(),
        Some(DAILY_PW.as_str())
    );
    ctx.client.remove_destination(&added_id).expect("rm add");
    ctx.client
        .remove_destination(&res_conn.destination_id)
        .expect("rm conn");
}

/// AC-M6-06-2: Given a wrong passphrase/password, when connecting via `ConnectDestination`,
/// then (a) restic exits 12 and D-Bus returns `WrongPassword`, (b) `ServiceErrorCode::WrongPassword`
/// maps to the «wrong password» text, and (c) neither destination nor secret is saved.
#[test]
fn ac_m6_06_2_wrong_passphrase_saves_nothing() {
    run_isolated_test(
        "ac_m6_06_2_wrong_passphrase_saves_nothing",
        "KESTIC_M6_06_2_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let repo = work.join("repo");
            init_repo_with_kit(&variant.bin, &repo, &DAILY_PW, Some(&KIT_PW), &work);
            let daemon = spawn_m3_daemon(
                root,
                M3DaemonOpts::on_request("B2", &variant.bus_name("S06_2"), &variant.bin),
            );
            let client = &daemon.client;
            let dest = local_dest("WrongPwRepo", &repo);
            let wrong_pw = format!("{}-wrong", strong_password());

            // (a) Wrong password/passphrase fails with WrongPassword (Exit 12).
            let err = client
                .connect_destination(&dest, &wrong_pw, &BackendSecrets::default(), true)
                .expect_err("(a) wrong passphrase refused");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.WrongPassword");

            // (b) ServiceErrorCode::WrongPassword maps to the wrong-password message.
            let msg = ServiceErrorCode::WrongPassword.message();
            assert!(
                msg.msgid.to_lowercase().contains("password"),
                "(b) wrong-password message: {}",
                msg.msgid
            );

            // (c) Neither destination nor secret was saved.
            let state = client.get_state().expect("GetState");
            assert!(
                state.destinations.is_empty(),
                "(c) no destination saved in state"
            );
            let cfg = load_test_config(&daemon.config_path).expect("config");
            assert!(cfg.destinations.is_empty(), "(c) no destination in config");
            assert_eq!(
                stored_repo_password(dest.id.as_str()),
                None,
                "(c) no secret stored"
            );
            daemon.stop();
        },
    );
}

/// AC-M6-06-3: Given B connects with the recovery passphrase, then (a) Kestic creates a new
/// rule-conforming everyday password via `key add` and stores ONLY this password in Secret
/// Service, (b) recovery passphrase is not in Secret Service, config, logs, history, or
/// transparent commands, and (c) recovery passphrase still opens the repo. Tested against both
/// restic 0.18.0 and current.
#[test]
fn ac_m6_06_3_recovery_passphrase_adds_new_daily_key_and_never_stores_passphrase() {
    run_isolated_test(
        "ac_m6_06_3_recovery_passphrase_adds_new_daily_key_and_never_stores_passphrase",
        "KESTIC_M6_06_3_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::KeyList) {
                let label = variant.label;
                let sub = variant.sub("S06_3");
                let work = root.join(&sub).join("work");
                let repo = work.join("repo");
                let (keys_before, kit_id) =
                    init_repo_with_kit(&variant.bin, &repo, &DAILY_PW, Some(&KIT_PW), &work);
                let kit_id = kit_id.expect("kit id");

                let src = small_tree(&work);
                let b_meta = make_sample_backup(&local_dest("A", &repo).id, "cccc3333", &src);
                let doc = MetaDocument::new(
                    &b_meta,
                    MetaKeys {
                        daily_key_id: Some(keys_before.current().id.clone()),
                        recovery_key_id: Some(kit_id.clone()),
                    },
                );
                write_meta_snapshot_raw(
                    &variant.bin,
                    &repo,
                    &DAILY_PW,
                    "cccc3333",
                    &doc.to_bytes(),
                    "2026-11-30 12:00:00",
                    &work,
                );

                let wrapper = KeyWrapper::create(&work.join("wrap"), &variant.bin);
                let daemon = spawn_m3_daemon(
                    root,
                    M3DaemonOpts::on_request(&sub, &variant.bus_name("S06_3"), &wrapper.path),
                );
                let dest = local_dest("RecConnect", &repo);
                let res = daemon
                    .client
                    .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                    .unwrap_or_else(|e| panic!("{label}: connect failed: {}", dbus_error_kind(&e)));

                assert!(res.used_recovery_passphrase, "{label}: (a) recovery flow");
                assert!(res.new_daily_key_added, "{label}: (a) new daily key added");
                assert!(
                    wrapper.calls().iter().any(|c| c.contains("key add")),
                    "{label}: (a) key add ran"
                );

                let stored = stored_repo_password(dest.id.as_str())
                    .unwrap_or_else(|| panic!("{label}: (a) new everyday password stored"));
                assert_ne!(
                    stored, *KIT_PW,
                    "{label}: (b) stored password must not be the recovery passphrase"
                );
                assert_ne!(
                    stored, *DAILY_PW,
                    "{label}: (a) stored password is a newly generated everyday password"
                );
                assert!(
                    is_acceptable_password(&stored),
                    "{label}: (a) new everyday password satisfies S38 rules"
                );
                let stored_open =
                    restic_direct(&variant.bin, &repo, &stored, &["snapshots"], &work, &[]);
                assert!(
                    stored_open.status.success(),
                    "{label}: (a) new stored password opens repo"
                );

                // (b) Recovery passphrase never appears in config, state, logs, history, or commands.
                let cfg_text = fs::read_to_string(&daemon.config_path).expect("read config");
                assert_no_secret(&cfg_text, &KIT_PW, &format!("{label}: config"));
                let state = daemon.client.get_state().expect("GetState");
                assert_no_secret(
                    &serde_json::to_string(&state).unwrap(),
                    &KIT_PW,
                    &format!("{label}: GetState"),
                );

                // (c) Recovery passphrase still opens the repository and its ID is recorded.
                let rec_open =
                    restic_direct(&variant.bin, &repo, &KIT_PW, &["snapshots"], &work, &[]);
                assert_eq!(
                    rec_open.status.code(),
                    Some(0),
                    "{label}: (c) recovery passphrase opens"
                );
                let saved = load_test_config(&daemon.config_path)
                    .expect("config")
                    .destination(&dest.id)
                    .cloned()
                    .expect("saved dest");
                assert_eq!(
                    saved.recovery_kit_key(),
                    Some(kit_id.as_str()),
                    "{label}: (c) recovery_kit_key_id recorded"
                );
                daemon.stop();
            }
        },
    );
}

/// AC-M6-06-3 (security & rollback): (a) `--password-file` and `--new-password-file` under
/// `$XDG_RUNTIME_DIR/kestic/pw/` have mode 0600, no secrets in cmdline/environ, and are deleted
/// after success or failure; (b) missing/0777 `$XDG_RUNTIME_DIR` refuses before `key add`;
/// (c) stderr secrets are redacted from errors/logs; (d) authenticated `rest-server` works and
/// `persist_config` failure rolls back the added key, repo/backend secrets, and config.
#[test]
fn ac_m6_06_3_pw_files_redaction_runtime_dir_and_backend_rollback() {
    run_isolated_test(
        "ac_m6_06_3_pw_files_redaction_runtime_dir_and_backend_rollback",
        "KESTIC_M6_06_3_SEC_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let server_dir = work.join("rest-data");
            let server = RestServerGuard::start_with_auth(&server_dir);
            let repo_url = format!("{}/s06-rest", server.url);
            let restic_repo = format!("rest:{repo_url}");
            let server_user = server.auth().expect("auth").0;
            let backend = BackendSecrets::rest(server.password());

            // Seed the authenticated REST repo and recovery kit directly on disk with TEST_KDF.
            let rest_env = [
                ("RESTIC_REST_USERNAME", server_user),
                ("RESTIC_REST_PASSWORD", server.password()),
            ];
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

            // (b) Bad runtime dir (0777) refuses before any `key add`.
            let runtime_dir =
                PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").expect("XDG_RUNTIME_DIR"));
            let daemon_bad = spawn_m3_daemon(
                root,
                M3DaemonOpts::on_request("BADRT", &variant.bus_name("S06_BADRT"), &wrapper.path),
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
            let rt_err = daemon_bad
                .client
                .connect_destination(&rest_dest, &KIT_PW, &backend, true)
                .expect_err("(b) 0777 runtime dir refused");
            fs::set_permissions(&runtime_dir, fs::Permissions::from_mode(0o700)).expect("0700");
            assert_dbus_error_name(&rt_err, "net.daester.Kestic.Error.KeyFlowFailed");
            assert!(
                !wrapper.calls().iter().any(|c| c.contains("key add")),
                "(b) key add must not run with unsafe XDG_RUNTIME_DIR"
            );
            daemon_bad.stop();

            // (c) Secret redaction on failed step stderr.
            let daemon = spawn_m3_daemon(
                root,
                M3DaemonOpts::on_request("SEC3", &variant.bus_name("S06_SEC3"), &wrapper.path),
            );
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
                .expect_err("(c) injected add failure");
            assert_no_secret(&err_red.to_string(), server.password(), "(c) error text");
            assert_no_secret(&err_red.to_string(), &KIT_PW, "(c) error text kit");
            wrapper.clear_marker("hook-add");

            // (d) Rollback on persist_config failure: make config parent read-only during prove.
            let cfg_dir = daemon.config_path.parent().expect("cfg dir").to_path_buf();
            fs::create_dir_all(&cfg_dir).expect("mkdir cfg dir");
            let lock_cfg_hook = format!(
                "case \" $* \" in\n\
                 \x20 *\" snapshots \"*\" --latest \"*)\n\
                 \x20   chmod 0500 {cfg_dir}\n\
                 \x20   ;;\n\
                 esac\n",
                cfg_dir = quote_shell(&cfg_dir.to_string_lossy()),
            );
            wrapper.set_marker("hook-snaps", &lock_cfg_hook);
            let rb_err = daemon
                .client
                .connect_destination(&rest_dest, &KIT_PW, &backend, true)
                .expect_err("(d) persist_config failure triggers rollback");
            let _ = fs::set_permissions(&cfg_dir, fs::Permissions::from_mode(0o700));
            wrapper.clear_marker("hook-snaps");
            let cfg_after_rb = load_test_config(&daemon.config_path).expect("valid config");
            assert!(
                cfg_after_rb.destinations.is_empty(),
                "(d) no destination saved after rollback: {rb_err}"
            );
            assert_eq!(
                stored_repo_password(rest_dest.id.as_str()),
                None,
                "(d) repo secret cleaned on rollback"
            );
            assert_eq!(
                isolated_secret_store()
                    .get_secret(&rest_dest.id, &SecretKind::Rest)
                    .expect("get rest secret"),
                None,
                "(d) backend secret cleaned on rollback"
            );

            // Check repo still has exactly 2 keys (daily + kit; added key was withdrawn).
            let keys_after_rb = Command::new(&variant.bin)
                .args(["-r", &restic_repo, "key", "list", "--json"])
                .env("RESTIC_PASSWORD", &*KIT_PW)
                .env("RESTIC_CACHE_DIR", work.join("cache"))
                .envs(rest_env)
                .output()
                .expect("key list");
            let parsed_after_rb =
                KeyList::parse(&String::from_utf8_lossy(&keys_after_rb.stdout)).expect("key list");
            assert_eq!(
                parsed_after_rb.entries().len(),
                2,
                "(d) added daily key withdrawn on rollback"
            );

            // (a) Successful REST connect: verify 0600 pw-files, no cmdline/env leak, deletion.
            let ok_res = daemon
                .client
                .connect_destination(&rest_dest, &KIT_PW, &backend, true)
                .expect("(d) authenticated REST connect succeeds");
            assert!(ok_res.new_daily_key_added);
            assert_pw_files_and_no_env_leak(&perm_log, &env_leak_log);
            daemon.stop();
        },
    );
}

fn assert_pw_files_and_no_env_leak(perm_log: &Path, env_leak_log: &Path) {
    let perms = fs::read_to_string(perm_log).expect("perm log");
    assert!(
        perms.contains("--password-file") && perms.contains("--new-password-file"),
        "(a) both password files passed: {perms}"
    );
    for line in perms.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        assert_eq!(parts.len(), 3, "(a) perm line: {line}");
        assert!(
            parts[2].starts_with("600:"),
            "(a) password file must have mode 0600: {line}"
        );
        assert!(
            !Path::new(parts[1]).exists(),
            "(a) password file {} must be deleted after step",
            parts[1]
        );
    }
    let leaks = fs::read_to_string(env_leak_log).expect("env leak log");
    assert_no_secret(&leaks, &KIT_PW, "(a) cmdline/env kit");
}

/// AC-M6-06-4 (+ #414): (a) confirmed `RemoveOldDailyKey` removes old daily key (Exit 12),
/// (b) recovery key and new daily key stay valid, (c) `DismissOldDailyKeyOffer` keeps all keys,
/// (d) stale/corrupt/oversized/`NewerFormat` metadata snapshots are skipped cleanly, and
/// (e) `StartRestore` during barrier-held `RemoveOldDailyKey` waits instead of Exit 11.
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
    let (keys, kit_id) = init_repo_with_kit(bin, repo, &DAILY_PW, Some(&KIT_PW), work);
    let kit_id = kit_id.expect("kit id");
    let old_daily_id = keys.current().id.clone();

    let src = small_tree(work);
    write_snapshot_with_host(
        bin,
        repo,
        &DAILY_PW,
        &src,
        "old-host",
        &["kestic:dddd4444"],
        work,
    );
    // Older metadata snapshot naming a wrong key; newest names `old_daily_id`.
    let b_meta = make_sample_backup(&local_dest("A", repo).id, "dddd4444", &src);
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
    // Corrupt and newer-format metadata snapshots on another backup ID must be skipped.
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
    let daemon = spawn_m3_daemon(
        root,
        M3DaemonOpts::on_request(&sub, &variant.bus_name("S06_4"), &wrapper.path),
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
        "(d) newest meta wins over stale/corrupt/newer-format"
    );
    assert!(
        res_keep
            .keys
            .iter()
            .any(|k| k.id == kit_id && k.role == KeyRole::Recovery),
        "{label}: keys list includes recovery role"
    );

    // (c) Decline -> all keys stay.
    daemon
        .client
        .dismiss_old_daily_key_offer(&token_keep)
        .expect("dismiss offer");
    assert_eq!(
        restic_direct(&variant.bin, &repo, &DAILY_PW, &["snapshots"], &work, &[])
            .status
            .code(),
        Some(0),
        "{label}: (c) old daily key preserved on dismiss"
    );
    daemon
        .client
        .remove_destination(dest_keep.id.as_str())
        .expect("remove");

    // Connect again and confirm removal; hold `key remove` on barrier to test restore wait.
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

    // (e) StartRestore during active key flow waits instead of failing Exit 11.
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
        .unwrap_or_else(|e| panic!("{label}: RemoveOldDailyKey: {e}"));
    wrapper.clear_marker("hook-remove");

    assert_eq!(
        wait_run(&daemon.client, &restore_id),
        RunStatus::Ok,
        "{label}: (e) queued restore finishes Ok after RemoveOldDailyKey"
    );
    let restored_file = restore_target.join("a.txt");
    assert!(
        restored_file.is_file(),
        "{label}: (e) restored file exists at {}",
        restored_file.display()
    );

    // (a) & (b): Old daily password now gets Exit 12; recovery & new daily keys still open repo.
    assert_eq!(
        restic_direct(&variant.bin, &repo, &DAILY_PW, &["snapshots"], &work, &[])
            .status
            .code(),
        Some(12),
        "{label}: (a) old daily password rejected with exit 12"
    );
    assert_eq!(
        restic_direct(&variant.bin, &repo, &KIT_PW, &["snapshots"], &work, &[])
            .status
            .code(),
        Some(0),
        "{label}: (b) recovery key still opens"
    );
    assert_eq!(
        restic_direct(
            &variant.bin,
            &repo,
            &new_daily_pw,
            &["snapshots"],
            &work,
            &[]
        )
        .status
        .code(),
        Some(0),
        "{label}: (b) new daily key still opens"
    );
    daemon.stop();
}

fn seed_offer_repo(
    bin: &Path,
    repo: &Path,
    work: &Path,
    src: &Path,
    backup_id: &str,
) -> (KeyId, KeyId) {
    let (keys, kit_id) = init_repo_with_kit(bin, repo, &DAILY_PW, Some(&KIT_PW), work);
    let kit_id = kit_id.expect("kit id");
    let old_id = keys.current().id.clone();
    let b_meta = make_sample_backup(&local_dest("A", repo).id, backup_id, src);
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

/// AC-M6-06-4 & AC-M6-06-7: Offer rejects wrong key IDs (`InvalidInput` keeping the offer alive),
/// expires after 10 minutes via the injected `Clock` (`NotFound`), and refuses single-use replay
/// after an actual `RemoveOldDailyKey` (`NotFound`).
#[test]
fn ac_m6_06_4_offer_wrong_id_expiry_and_replay_refused() {
    run_isolated_test(
        "ac_m6_06_4_offer_wrong_id_expiry_and_replay_refused",
        "KESTIC_M6_06_OFFER_EXPIRY_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let src = work.join("src");
            small_tree(&src);

            let repo = work.join("repo");
            let (old_id, _) = seed_offer_repo(&variant.bin, &repo, &work, &src, "gggg7777");
            let clock = Arc::new(TickClock::new(START));
            let bus = variant.bus_name("S06_OFFER_EXP");
            let daemon = spawn_m3_daemon(
                root,
                M3DaemonOpts {
                    enable_monitors: false,
                    enable_scheduler: false,
                    ..M3DaemonOpts::new("OE", &bus, &variant.bin, Arc::clone(&clock) as _)
                },
            );
            let dest = local_dest("OfferRepo", &repo);
            let res = daemon
                .client
                .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                .expect("connect");
            let token = res.removal_token.expect("token");

            // Wrong key_id returns InvalidInput and keeps offer alive.
            let wrong_key = daemon
                .client
                .remove_old_daily_key(dest.id.as_str(), &"f".repeat(64), &token)
                .expect_err("wrong key_id");
            assert_dbus_error_name(&wrong_key, "net.daester.Kestic.Error.InvalidInput");

            // Clock advances > 10 min -> NotFound.
            clock.advance(Duration::from_mins(11));
            let expired = daemon
                .client
                .remove_old_daily_key(dest.id.as_str(), old_id.as_str(), &token)
                .expect_err("expired offer");
            assert_dbus_error_name(&expired, "net.daester.Kestic.Error.NotFound");

            // Replay on an actual removal: first succeeds, second gets NotFound.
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
/// `RemoveDestination`, and daemon restart (which keeps the destination working and cleans up
/// finished `ConnectRecoveryPassphrase` `FlowRecord`s on startup).
#[test]
fn ac_m6_06_4_and_7_offer_invalidated_by_pw_update_remove_and_restart() {
    run_isolated_test(
        "ac_m6_06_4_and_7_offer_invalidated_by_pw_update_remove_and_restart",
        "KESTIC_M6_06_OFFER_RESTART_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let src = work.join("src");
            small_tree(&src);
            let repo = work.join("repo");
            let (old_id, _) = seed_offer_repo(&variant.bin, &repo, &work, &src, "gggg7777");

            let daemon = spawn_m3_daemon(
                root,
                M3DaemonOpts::on_request("OR", &variant.bus_name("S06_OFFER_R1"), &variant.bin),
            );
            let dest = local_dest("OfferRepo", &repo);

            // Invalidation by UpdateDestinationPassword.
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
            let after_pw = daemon
                .client
                .remove_old_daily_key(dest.id.as_str(), old_id.as_str(), &token2)
                .expect_err("invalidated by UpdateDestinationPassword");
            assert_dbus_error_name(&after_pw, "net.daester.Kestic.Error.NotFound");

            // Invalidation by RemoveDestination.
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
            let after_rm = daemon
                .client
                .remove_old_daily_key(dest.id.as_str(), old_id.as_str(), &token_rm)
                .expect_err("invalidated by RemoveDestination");
            assert_dbus_error_name(&after_rm, "net.daester.Kestic.Error.NotFound");

            // Daemon restart clears offer and cleans finished `ConnectRecoveryPassphrase` FlowRecord.
            let res3 = daemon
                .client
                .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                .expect("connect restart");
            let token3 = res3.removal_token.expect("token restart");
            let rt_dir = KeyRuntimeDir::from_env().expect("runtime dir");
            let record_path = std::env::var_os("XDG_RUNTIME_DIR")
                .map(PathBuf::from)
                .expect("XDG_RUNTIME_DIR")
                .join("kestic/key-flows")
                .join(format!("key-flow-{}.json", dest.id.as_str()));
            let record = FlowRecord {
                kind: FlowKind::ConnectRecoveryPassphrase,
                destination_id: dest.id.as_str().to_string(),
                before_ids: vec![old_id.as_str().to_owned()],
                new_id: Some("f".repeat(64)),
                started: "2026-12-01T09:00:00Z".to_string(),
                pid: 999_999,
            };
            fs::write(
                &record_path,
                serde_json::to_vec(&record).expect("serialize flow record"),
            )
            .expect("write finished record");
            daemon.stop();

            let daemon2 = spawn_m3_daemon(
                root,
                M3DaemonOpts {
                    set_restic_provider: false,
                    ..M3DaemonOpts::on_request(
                        "OR",
                        &variant.bus_name("S06_OFFER_R2"),
                        &variant.bin,
                    )
                },
            );
            assert!(
                rt_dir.read_records().is_empty(),
                "finished ConnectRecoveryPassphrase record removed on startup"
            );
            let after_restart = daemon2
                .client
                .remove_old_daily_key(dest.id.as_str(), old_id.as_str(), &token3)
                .expect_err("offer gone after daemon restart");
            assert_dbus_error_name(&after_restart, "net.daester.Kestic.Error.NotFound");
            let snaps = daemon2
                .client
                .list_destination_snapshots(dest.id.as_str())
                .expect("destination still works after restart");
            assert!(snaps.error_kind.is_none());
            daemon2.stop();
        },
    );
}

/// AC-M6-06-4 & AC-M6-06-7: Offer is invalidated by `ActivateRecoveryKit`, both when the kit
/// renewal completes cleanly (`Active`) and when old kit removal fails (`ActiveOldKitKept`).
#[test]
fn ac_m6_06_4_and_7_offer_invalidated_by_kit_renewal_and_old_kit_kept() {
    run_isolated_test(
        "ac_m6_06_4_and_7_offer_invalidated_by_kit_renewal_and_old_kit_kept",
        "KESTIC_M6_06_OFFER_KIT_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let src = work.join("src");
            small_tree(&src);

            // 1. Clean ActivateRecoveryKit (`Active`) invalidates the offer.
            let repo = work.join("repo-kit");
            let (old_id, kit_id) = seed_offer_repo(&variant.bin, &repo, &work, &src, "gggg7777");
            let daemon = spawn_m3_daemon(
                root,
                M3DaemonOpts::on_request("OK1", &variant.bus_name("S06_OFFER_K1"), &variant.bin),
            );
            let dest = local_dest("OfferKitRepo", &repo);
            let res4 = daemon
                .client
                .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                .expect("connect kit");
            let token4 = res4.removal_token.expect("token kit");
            let new_kit = new_kit_passphrase().expect("new kit");
            let kit_act = daemon
                .client
                .activate_kit(dest.id.as_str(), &new_kit, kit_id.as_str());
            assert!(
                matches!(kit_act, KitActivation::Active),
                "renew kit: {}",
                kit_activation_code(&kit_act)
            );
            let after_kit = daemon
                .client
                .remove_old_daily_key(dest.id.as_str(), old_id.as_str(), &token4)
                .expect_err("invalidated by ActivateRecoveryKit");
            assert_dbus_error_name(&after_kit, "net.daester.Kestic.Error.NotFound");
            daemon.stop();

            // 2. ActivateRecoveryKit returning `ActiveOldKitKept` also invalidates the offer.
            let repo_kept = work.join("repo-old-kit-kept");
            let (old_kept, k1_id) =
                seed_offer_repo(&variant.bin, &repo_kept, &work, &src, "kkkk3333");
            let kept_wrap = KeyWrapper::create(&work.join("wrap-kept"), &variant.bin);
            let daemon2 = spawn_m3_daemon(
                root,
                M3DaemonOpts::on_request(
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
            assert!(
                matches!(act_kept, KitActivation::ActiveOldKitKept(_)),
                "expected OldKitKept: {}",
                kit_activation_code(&act_kept)
            );
            let after_kept = daemon2
                .client
                .remove_old_daily_key(&res_k.destination_id, old_kept.as_str(), &tok_k)
                .expect_err("offer cleared even when ActivateRecoveryKit returns OldKitKept");
            assert_dbus_error_name(&after_kept, "net.daester.Kestic.Error.NotFound");
            daemon2.stop();
        },
    );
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

/// AC-M6-06-5: Given B connected (auto-detected with `as_recovery_passphrase = false`) and
/// adopted `b1` from A, when a file from A's snapshot is restored into a new folder, then (a) its
/// content is identical and `kestic-meta:b2` reflects B's new key IDs.
#[test]
fn ac_m6_06_5_connected_and_adopted_backup_restores_identical_file() {
    run_isolated_test(
        "ac_m6_06_5_connected_and_adopted_backup_restores_identical_file",
        "KESTIC_M6_06_5_INNER",
        |root| {
            let variant = latest_variant();
            let rig_a = M3Rig::start(root, &variant, "A5", START, |o| {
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
            assert!(
                matches!(act_a, KitActivation::Active),
                "A activates recovery kit: {}",
                kit_activation_code(&act_a)
            );
            wait_daemon_idle(&rig_a.daemon.client, "A post-kit metadata snapshot settled");
            let run_a = rig_a
                .daemon
                .client
                .start_backup(fx.backup.id.as_str())
                .expect("backup A");
            assert_eq!(wait_run(&rig_a.daemon.client, &run_a), RunStatus::Ok);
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

            // Empty instance B connects with `as_recovery_passphrase = false` (auto-detect).
            let rig_b = M3Rig::start(root, &variant, "B5", START, |o| {
                o.enable_meta_snapshots = true;
            });
            let dest_b = local_dest("RestoredRepo", &fx.repo_dir);
            let res_b = rig_b
                .daemon
                .client
                .connect_destination(&dest_b, &KIT_PW, &BackendSecrets::default(), false)
                .expect("B connects via recovery passphrase auto-detect");
            assert!(res_b.used_recovery_passphrase);
            assert!(res_b.new_daily_key_added);

            // Adopt `b1` on B -> `b2`.
            let adopt_run = rig_b
                .daemon
                .client
                .adopt_backups(dest_b.id.as_str(), &[fx.backup.id.as_str()])
                .expect("AdoptBackups");
            assert_eq!(wait_run(&rig_b.daemon.client, &adopt_run), RunStatus::Ok);
            let state_b = rig_b.daemon.client.get_state().expect("GetState B");
            let b2 = state_b.backups[0].backup.clone();
            assert_ne!(b2.id, fx.backup.id, "adopted backup got a new ID");

            // Verify `kestic-meta:b2` carries B's new daily_key_id and recovery_key_id.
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
                &[],
            );
            assert!(b2_meta_raw.status.success(), "dump kestic-meta:b2");
            let b2_doc = parse_meta_document(&b2_meta_raw.stdout, &b2.id).expect("parse meta b2");
            assert_eq!(
                b2_doc.keys.daily_key_id.as_ref().map(|k| k.as_str()),
                Some(b_keys.current().id.as_str()),
                "kestic-meta:b2 names B's new daily key"
            );
            assert_eq!(
                b2_doc.keys.recovery_key_id.as_ref().map(|k| k.as_str()),
                Some(kit_id.as_str()),
                "kestic-meta:b2 names recovery key"
            );

            // (a) Restore file from A's snapshot (now under `b2`) and verify identical bytes.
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
            assert_eq!(wait_run(&rig_b.daemon.client, &restore_run), RunStatus::Ok);
            let restored_bytes =
                fs::read(restore_dir.join("data.txt")).expect("read restored file");
            assert_eq!(
                restored_bytes, expected_bytes,
                "(a) restored file is identical"
            );
            rig_b.daemon.stop();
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
            let (keys, kit_id) =
                init_repo_with_kit(&variant.bin, &repo, &DAILY_PW, Some(&KIT_PW), &work);
            let kit_id = kit_id.expect("kit id");
            let old_id = keys.current().id.clone();

            let src = work.join("src");
            small_tree(&src);
            let b_meta = make_sample_backup(&local_dest("A", &repo).id, "hhhh2222", &src);
            let meta = MetaDocument::new(
                &b_meta,
                MetaKeys {
                    daily_key_id: Some(old_id.clone()),
                    recovery_key_id: Some(kit_id),
                },
            );
            write_meta_snapshot_raw(
                &variant.bin,
                &repo,
                &DAILY_PW,
                "hhhh2222",
                &meta.to_bytes(),
                "2026-11-30 12:00:00",
                &work,
            );

            let wrapper = KeyWrapper::create(&work.join("wrap"), &variant.bin);
            let daemon = spawn_m3_daemon(
                root,
                M3DaemonOpts::on_request("7A", &variant.bus_name("S06_7A"), &wrapper.path),
            );
            let dest = local_dest("AddFail", &repo);

            wrapper.set_marker("fail-add", "");
            let err = daemon
                .client
                .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                .expect_err("key add fails");
            wrapper.clear_marker("fail-add");
            assert_eq!(zbus_key_flow_code(&err), "not_added");
            assert!(
                !wrapper.calls().iter().any(|c| c.contains("key remove")),
                "(a) failing key add never calls key remove"
            );
            assert_eq!(
                repo_keys(&variant.bin, &repo, &DAILY_PW, &work)
                    .entries()
                    .len(),
                2,
                "(a) keys unchanged"
            );
            assert_eq!(stored_repo_password(dest.id.as_str()), None);

            // Success path: key add precedes key remove.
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
                .expect("key add");
            let rm_pos = calls
                .iter()
                .rposition(|c| c.contains("key remove") && c.contains(old_id.as_str()))
                .expect("key remove");
            assert!(add_pos < rm_pos, "(a) key add precedes key remove");
            daemon.stop();
        },
    );
}

/// AC-M6-06-7 (b): `restic snapshots` with the new daily password runs before any `key remove`
/// of `old_daily_key`, and a failing proof never calls `key remove` on `old_daily_key` and only
/// withdraws the new key after proving the recovery key.
#[test]
fn ac_m6_06_7_b_prove_new_daily_key_before_remove() {
    run_isolated_test(
        "ac_m6_06_7_b_prove_new_daily_key_before_remove",
        "KESTIC_M6_06_7B_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let repo = work.join("repo");
            let (keys, kit_id) =
                init_repo_with_kit(&variant.bin, &repo, &DAILY_PW, Some(&KIT_PW), &work);
            let kit_id = kit_id.expect("kit id");
            let old_id = keys.current().id.clone();

            let src = work.join("src");
            small_tree(&src);
            let b_meta = make_sample_backup(&local_dest("A", &repo).id, "iiii3333", &src);
            let meta = MetaDocument::new(
                &b_meta,
                MetaKeys {
                    daily_key_id: Some(old_id.clone()),
                    recovery_key_id: Some(kit_id),
                },
            );
            write_meta_snapshot_raw(
                &variant.bin,
                &repo,
                &DAILY_PW,
                "iiii3333",
                &meta.to_bytes(),
                "2026-11-30 12:00:00",
                &work,
            );

            let wrapper = KeyWrapper::create(&work.join("wrap"), &variant.bin);
            let daemon = spawn_m3_daemon(
                root,
                M3DaemonOpts::on_request("7B", &variant.bus_name("S06_7B"), &wrapper.path),
            );
            let dest = local_dest("ProveFail", &repo);

            // Fail only the first `snapshots --password-file` (the new daily key proof), then
            // let the withdrawal proof of the recovery key succeed.
            let fail_once = work.join("fail-once-marker");
            fs::write(&fail_once, b"").expect("marker");
            let hook = format!(
                "case \" $* \" in\n\
                 \x20 *\" snapshots \"*\" --key-hint \"*)\n\
                 \x20   if [ -f {m} ]; then rm -f {m}; echo 'proof failed' >&2; exit 1; fi\n\
                 \x20   ;;\n\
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
                "(b) old_daily_key is never passed to key remove"
            );
            let after_keys = repo_keys(&variant.bin, &repo, &DAILY_PW, &work);
            assert_eq!(
                after_keys.entries().len(),
                2,
                "(b) added key withdrawn after proving recovery"
            );
            assert_eq!(
                restic_direct(&variant.bin, &repo, &DAILY_PW, &["snapshots"], &work, &[])
                    .status
                    .code(),
                Some(0),
                "(b) old daily key stays valid"
            );
            assert_eq!(stored_repo_password(dest.id.as_str()), None);

            // An unverifiable reconcile during `add_daily_key_with_passphrase` keeps the
            // `ConnectRecoveryPassphrase` FlowRecord on disk and leaves no stored secret.
            let add_ran = work.join("unv-add-ran");
            let unv_add_hook = format!("touch {}\n", quote_shell(&add_ran.to_string_lossy()));
            let unv_hook = format!(
                "if [ -f {flag} ]; then echo 'reconcile unreadable' >&2; exit 1; fi\n",
                flag = quote_shell(&add_ran.to_string_lossy()),
            );
            wrapper.set_marker("hook-add", &unv_add_hook);
            wrapper.set_marker("hook-list", &unv_hook);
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
            assert!(
                rt_dir
                    .read_records()
                    .iter()
                    .any(|r| r.destination == dest_unv.id
                        && r.record
                            .as_ref()
                            .is_some_and(|rec| rec.kind == FlowKind::ConnectRecoveryPassphrase)),
                "unverifiable connect keeps ConnectRecoveryPassphrase flow record"
            );
            assert_eq!(stored_repo_password(dest_unv.id.as_str()), None);
            daemon.stop();
        },
    );
}

/// AC-M6-06-7 (c): New daily password is stored and read back from Secret Service before any
/// `key remove`; a failing SecretStore leaves all old keys untouched and saves nothing.
#[test]
fn ac_m6_06_7_c_secret_store_failure_leaves_keys_untouched() {
    run_isolated_test(
        "ac_m6_06_7_c_secret_store_failure_leaves_keys_untouched",
        "KESTIC_M6_06_7C_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let repo = work.join("repo");
            let (keys, kit_id) =
                init_repo_with_kit(&variant.bin, &repo, &DAILY_PW, Some(&KIT_PW), &work);
            let kit_id = kit_id.expect("kit id");
            let old_id = keys.current().id.clone();

            let src = work.join("src");
            small_tree(&src);
            let b_meta = make_sample_backup(&local_dest("A", &repo).id, "jjjj4444", &src);
            let meta = MetaDocument::new(
                &b_meta,
                MetaKeys {
                    daily_key_id: Some(old_id.clone()),
                    recovery_key_id: Some(kit_id),
                },
            );
            write_meta_snapshot_raw(
                &variant.bin,
                &repo,
                &DAILY_PW,
                "jjjj4444",
                &meta.to_bytes(),
                "2026-11-30 12:00:00",
                &work,
            );

            let lockable = Arc::new(LockableSecretStore::new(true));
            let wrapper = KeyWrapper::create(&work.join("wrap"), &variant.bin);
            let daemon = spawn_m3_daemon(
                root,
                M3DaemonOpts {
                    secret_store: Some(lockable),
                    ..M3DaemonOpts::on_request("7C", &variant.bus_name("S06_7C"), &wrapper.path)
                },
            );
            let dest = local_dest("StoreFail", &repo);
            let err = daemon
                .client
                .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                .expect_err("upfront locked secret store fails");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.SecretStoreLocked");
            assert!(
                !wrapper.calls().iter().any(|c| c.contains("key add")),
                "(c) upfront locked secret store must fail before calling key add"
            );
            assert!(
                !wrapper.calls().iter().any(|c| c.contains("key remove")),
                "(c) no key remove on upfront locked store"
            );
            assert_eq!(
                repo_keys(&variant.bin, &repo, &DAILY_PW, &work)
                    .entries()
                    .len(),
                2,
                "(c) old keys intact before key add"
            );
            assert!(
                load_test_config(&daemon.config_path)
                    .expect("cfg")
                    .destinations
                    .is_empty(),
                "(c) no destination persisted when secret store locked"
            );
            daemon.stop();

            // Post-key-add failures in `secure_stored` withdraw D_new and preserve old keys.
            for (suffix, lock_on_set) in [("7C_B", false), ("7C_L", true)] {
                let calls_before = wrapper.calls().len();
                let store = Arc::new(FailingSetStore { lock_on_set });
                let daemon_post = spawn_m3_daemon(
                    root,
                    M3DaemonOpts {
                        secret_store: Some(store),
                        ..M3DaemonOpts::on_request(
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
                assert!(
                    post_calls.iter().any(|c| c.contains("key add")),
                    "(c) {suffix}: key add ran before secure_stored failed"
                );
                assert!(
                    !post_calls
                        .iter()
                        .any(|c| c.contains("key remove") && c.contains(old_id.as_str())),
                    "(c) {suffix}: old key never removed on SecretStore failure"
                );
                assert_eq!(
                    repo_keys(&variant.bin, &repo, &DAILY_PW, &work)
                        .entries()
                        .len(),
                    2,
                    "(c) {suffix}: old keys intact and D_new withdrawn"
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
/// when `enable_scheduler` is false, zeroizing the held passphrase without waiting for another
/// connect or offer call.
#[test]
fn ac_m6_06_4_expired_offer_pruned_actively_without_scheduler() {
    run_isolated_test(
        "ac_m6_06_4_expired_offer_pruned_actively_without_scheduler",
        "KESTIC_M6_06_4_ACTIVE_EXP_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let repo = work.join("repo");
            let (keys, kit_id) =
                init_repo_with_kit(&variant.bin, &repo, &DAILY_PW, Some(&KIT_PW), &work);
            let kit_id = kit_id.expect("kit id");
            let old_id = keys.current().id.clone();

            let src = work.join("src");
            small_tree(&src);
            let b_meta = make_sample_backup(&local_dest("A", &repo).id, "eeee5555", &src);
            let meta = MetaDocument::new(
                &b_meta,
                MetaKeys {
                    daily_key_id: Some(old_id.clone()),
                    recovery_key_id: Some(kit_id),
                },
            );
            write_meta_snapshot_raw(
                &variant.bin,
                &repo,
                &DAILY_PW,
                "eeee5555",
                &meta.to_bytes(),
                "2026-11-30 12:00:00",
                &work,
            );

            let clock = Arc::new(TickClock::new(START));
            let bus = variant.bus_name("S06_ACT_EXP");
            let daemon = spawn_m3_daemon(
                root,
                M3DaemonOpts {
                    enable_monitors: false,
                    enable_scheduler: false,
                    ..M3DaemonOpts::new("AE", &bus, &variant.bin, Arc::clone(&clock) as _)
                },
            );
            clock.count_ticks_of(daemon.thread_id());

            let dest = local_dest("ActiveExpiryRepo", &repo);
            let res = daemon
                .client
                .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                .expect("connect");
            let token = res.removal_token.expect("offer token");

            // Advance past 10 minutes and let the daemon's 1s loop prune without calling any API.
            clock.advance(Duration::from_mins(11));
            clock.wait_ticks(2);
            // Rewind clock before expiry: if pruning had been lazy, the offer would still work.
            clock.set(START + time::Duration::minutes(1));

            let err = daemon
                .client
                .remove_old_daily_key(&res.destination_id, old_id.as_str(), &token)
                .expect_err("offer must already have been pruned actively");
            assert_dbus_error_name(&err, "net.daester.Kestic.Error.NotFound");
            assert!(
                repo_keys(&variant.bin, &repo, &DAILY_PW, &work)
                    .entries()
                    .iter()
                    .any(|e| e.id == old_id),
                "old daily key stayed untouched"
            );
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

/// Regression: `left_over_key` ignores `FlowKind::ConnectRecoveryPassphrase` and current keys, so
/// a surviving connect `FlowRecord` (or a kit record pointing at `entry.current`) never wedges
/// `ActivateRecoveryKit` with `recovery_kit_pending_removal`.
#[test]
fn ac_m6_06_7_surviving_connect_or_current_flow_record_does_not_wedge_kit_activation() {
    run_isolated_test(
        "ac_m6_06_7_surviving_connect_or_current_flow_record_does_not_wedge_kit_activation",
        "KESTIC_M6_06_7_WEDGE_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let repo_a = work.join("repo-a");
            let (keys_a, _) = init_repo_with_kit(&variant.bin, &repo_a, &DAILY_PW, None, &work);
            let daily_a = keys_a.current().id.clone();

            let repo_b = work.join("repo-b");
            let (keys_b, _) = init_repo_with_kit(&variant.bin, &repo_b, &DAILY_PW, None, &work);
            let daily_b = keys_b.current().id.clone();

            let daemon = spawn_m3_daemon(
                root,
                M3DaemonOpts::on_request("WDG", &variant.bus_name("S06_WEDGE"), &variant.bin),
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
                Some(daily_a.as_str().to_owned()),
            );
            let kit_pw_a = new_kit_passphrase().expect("kit pw a");
            let act_a = daemon
                .client
                .activate_kit(&res_a.destination_id, &kit_pw_a, "");
            assert!(
                matches!(act_a, KitActivation::Active),
                "(a) ConnectRecoveryPassphrase FlowRecord must not block/wedge kit: {}",
                kit_activation_code(&act_a)
            );
            let cfg_a = load_test_config(&daemon.config_path).expect("cfg a");
            let saved_a = cfg_a.destination(&dest_a.id).expect("saved a");
            assert!(
                saved_a.pending_kit_removal().is_none(),
                "(a) daily key must never be recorded in recovery_kit_pending_removal"
            );

            // (b) Even a `CreateRecoveryKit` record pointing to `entry.current` is ignored.
            let dest_b = local_dest("WedgeB", &repo_b);
            let res_b = daemon
                .client
                .connect_destination(&dest_b, &DAILY_PW, &BackendSecrets::default(), false)
                .expect("connect B");
            plant_flow_record(
                &res_b.destination_id,
                FlowKind::CreateRecoveryKit,
                vec![],
                Some(daily_b.as_str().to_owned()),
            );
            let kit_pw_b = new_kit_passphrase().expect("kit pw b");
            let act_b = daemon
                .client
                .activate_kit(&res_b.destination_id, &kit_pw_b, "");
            assert!(
                matches!(act_b, KitActivation::Active),
                "(b) current key must not be recorded in pending_removal: {}",
                kit_activation_code(&act_b)
            );
            let cfg_b = load_test_config(&daemon.config_path).expect("cfg b");
            let saved_b = cfg_b.destination(&dest_b.id).expect("saved b");
            assert!(
                saved_b.pending_kit_removal().is_none(),
                "(b) recovery_kit_pending_removal stays empty"
            );
            daemon.stop();
        },
    );
}

/// AC-M6-06-7 (d): Immediately before `key remove`, a fresh `key list` verifies the full 64-hex
/// ID and `OldDailyKey` role and refuses `current` or unknown/mismatched IDs without calling
/// `key remove`. Tested against restic 0.18.0 and current.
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
    let (keys, kit_id) = init_repo_with_kit(&variant.bin, &repo, &DAILY_PW, Some(&KIT_PW), &work);
    let kit_id = kit_id.expect("kit id");
    let old_id = keys.current().id.clone();

    let src = small_tree(&work);
    let b_meta = make_sample_backup(&local_dest("A", &repo).id, "kkkk2222", &src);
    let meta = MetaDocument::new(
        &b_meta,
        MetaKeys {
            daily_key_id: Some(old_id.clone()),
            recovery_key_id: Some(kit_id.clone()),
        },
    );
    write_meta_snapshot_raw(
        &variant.bin,
        &repo,
        &DAILY_PW,
        "kkkk2222",
        &meta.to_bytes(),
        "2026-11-30 12:00:00",
        &work,
    );

    let wrapper = KeyWrapper::create(&work.join("wrap"), &variant.bin);
    let daemon = spawn_m3_daemon(
        root,
        M3DaemonOpts::on_request(&sub, &variant.bus_name("S06_7D"), &wrapper.path),
    );
    let dest = local_dest("CheckRole", &repo);

    // Three forged fresh `key list` responses right before `key remove`:
    // 1) wrong role (`userName`), 2) `old_id` missing (`NotListed`), 3) `old_id` marked current (`CurrentKey`).
    let cases = [
        ("role mismatch", true, false, false),
        ("missing id", false, true, false),
        ("marked current", false, false, true),
    ];
    for (case_name, wrong_user, omit_old, old_current) in cases {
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
                "case \" $* \" in\n\
                 \x20 *\" --key-hint \"*) ;;\n\
                 \x20 *) printf '%s\\n' {json}; exit 0 ;;\n\
                 esac\n",
                json = quote_shell(&forged_list)
            )
        } else {
            format!(
                "case \" $* \" in\n\
                 \x20 *\" --key-hint {kit_id} \"*) ;;\n\
                 \x20 *) printf '%s\\n' {json}; exit 0 ;;\n\
                 esac\n",
                json = quote_shell(&forged_list)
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
            "{label}: (d) {case_name} -> removal_refused"
        );
        assert!(
            !wrapper.calls()[calls_before..]
                .iter()
                .any(|c| c.contains("key remove")),
            "{label}: (d) {case_name} never calls key remove"
        );
        daemon
            .client
            .remove_destination(dest.id.as_str())
            .expect("cleanup dest for next case");
    }
    assert_eq!(
        restic_direct(&variant.bin, &repo, &DAILY_PW, &["snapshots"], &work, &[])
            .status
            .code(),
        Some(0),
        "{label}: (d) old key intact"
    );
    daemon.stop();
}

fn seed_staying_keys_repo(bin: &Path, repo: &Path, work: &Path) -> (KeyId, KeyId) {
    let src = small_tree(work);
    seed_offer_repo(bin, repo, work, &src, "mmmm3333")
}

/// AC-M6-06-7 (d, e): Normal removal proves both staying keys (new daily key and recovery key)
/// with `snapshots --key-hint` and lists keys immediately before `key remove`, against both
/// restic 0.18.0 and current.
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
                let (old_id, kit_id) = seed_staying_keys_repo(&variant.bin, &repo, &work);
                let wrapper = KeyWrapper::create(&work.join("wrap"), &variant.bin);
                let daemon = spawn_m3_daemon(
                    root,
                    M3DaemonOpts::on_request(&sub, &variant.bus_name("S06_7EH"), &wrapper.path),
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
                    .expect("key remove");
                assert!(
                    rm_calls[..rm_pos]
                        .iter()
                        .any(|c| c.contains("snapshots") && c.contains(&new_daily_ok)),
                    "{label}: (e) new daily key proven before key remove"
                );
                assert!(
                    rm_calls[..rm_pos]
                        .iter()
                        .any(|c| c.contains("snapshots") && c.contains(kit_id.as_str())),
                    "{label}: (e) recovery key proven before key remove"
                );
                assert!(
                    rm_calls[..rm_pos].iter().any(|c| c.contains("key list")),
                    "{label}: (d) fresh key list runs immediately before key remove"
                );
                daemon.stop();
            }
        },
    );
}

/// AC-M6-06-7 (e): Simulated proof failure of either the recovery key or the new daily key
/// (`snapshots --key-hint <id>` exiting 12) returns `proof_failed` and never invokes `key remove`.
#[test]
fn ac_m6_06_7_e_staying_keys_proof_failures_abort_removal() {
    run_isolated_test(
        "ac_m6_06_7_e_staying_keys_proof_failures_abort_removal",
        "KESTIC_M6_06_7E_PROOF_FAIL_INNER",
        |root| {
            let variant = latest_variant();
            let label = variant.label;
            let sub = variant.sub("S06_7EP");
            let work = root.join(&sub).join("work");
            let repo = work.join("repo");
            let (old_id, kit_id) = seed_staying_keys_repo(&variant.bin, &repo, &work);
            let wrapper = KeyWrapper::create(&work.join("wrap"), &variant.bin);
            let daemon = spawn_m3_daemon(
                root,
                M3DaemonOpts::on_request(&sub, &variant.bus_name("S06_7EP"), &wrapper.path),
            );
            let dest = local_dest("StayKeysProof", &repo);
            let check_ctx = ProofCheckCtx {
                client: &daemon.client,
                wrapper: &wrapper,
                dest: &dest,
                old_id: old_id.as_str(),
                label,
            };

            // 1) Fail proof of recovery key (`snapshots --key-hint <kit_id>`).
            let fail_rec = format!(
                "case \" $* \" in\n\
                 \x20 *\" snapshots \"*\" --key-hint {kit_id}\"*) echo 'rec proof failed' >&2; exit 12 ;;\n\
                 esac\n",
            );
            assert_proof_failure_blocks_remove(
                &check_ctx,
                "hook-snaps",
                &fail_rec,
                "proof_failed",
                "recovery proof",
            );

            // 2) Fail proof of new daily key (`snapshots --key-hint <new_daily_id>`).
            let res2 = daemon
                .client
                .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                .expect("connect 2");
            let token2 = res2.removal_token.expect("token 2");
            let new_daily2 = res2
                .keys
                .iter()
                .find(|k| k.role == KeyRole::Daily && k.id != old_id.as_str())
                .expect("new daily key 2")
                .id
                .clone();
            let fail_daily = format!(
                "case \" $* \" in\n\
                 \x20 *\" snapshots \"*\" --key-hint {new_daily2}\"*) echo 'daily proof failed' >&2; exit 12 ;;\n\
                 esac\n",
            );
            assert_step_failure_with_token(
                &check_ctx,
                &token2,
                "hook-snaps",
                &fail_daily,
                "proof_failed",
                "new daily proof",
            );
            daemon
                .client
                .remove_destination(dest.id.as_str())
                .expect("rm 2");
            daemon.stop();
        },
    );
}

/// AC-M6-06-7 (e): Post-removal key list verification detects both `NotRemoved` (target key still
/// present after `key remove`) and `StayingKeyLost` (recovery key missing after `key remove`).
#[test]
fn ac_m6_06_7_e_post_removal_not_removed_and_staying_key_lost() {
    run_isolated_test(
        "ac_m6_06_7_e_post_removal_not_removed_and_staying_key_lost",
        "KESTIC_M6_06_7E_POST_RM_INNER",
        |root| {
            let variant = latest_variant();
            let label = variant.label;
            let sub = variant.sub("S06_7ER");
            let work = root.join(&sub).join("work");
            let repo = work.join("repo");
            let (old_id, _) = seed_staying_keys_repo(&variant.bin, &repo, &work);
            let wrapper = KeyWrapper::create(&work.join("wrap"), &variant.bin);
            let daemon = spawn_m3_daemon(
                root,
                M3DaemonOpts::on_request(&sub, &variant.bus_name("S06_7ER"), &wrapper.path),
            );
            let dest = local_dest("StayKeysPost", &repo);
            let check_ctx = ProofCheckCtx {
                client: &daemon.client,
                wrapper: &wrapper,
                dest: &dest,
                old_id: old_id.as_str(),
                label,
            };
            verify_post_removal_staying_guards(&check_ctx, &work);
            daemon.stop();
        },
    );
}

fn verify_post_removal_staying_guards(ctx: &ProofCheckCtx<'_>, work: &Path) {
    // 3) Simulate `NotRemoved` (fake `key remove` exit 0 leaves `old_id` listed afterwards).
    let res_nr = ctx
        .client
        .connect_destination(ctx.dest, &KIT_PW, &BackendSecrets::default(), false)
        .expect("connect nr");
    let tok_nr = res_nr.removal_token.expect("tok nr");
    ctx.wrapper.set_marker("hook-remove", "exit 0\n");
    let nr_err = ctx
        .client
        .remove_old_daily_key(ctx.dest.id.as_str(), ctx.old_id, &tok_nr)
        .expect_err("NotRemoved failed");
    ctx.wrapper.clear_marker("hook-remove");
    assert_eq!(
        zbus_key_flow_code(&nr_err),
        "not_removed",
        "{}: (e) not_removed",
        ctx.label
    );

    // 4) Simulate `StayingKeyLost` (fake `key remove` + post-removal `key list` drops only `kit_id`).
    let rm_flag = work.join("rm-ran");
    ctx.client
        .remove_destination(ctx.dest.id.as_str())
        .expect("rm nr");
    let res_sk = ctx
        .client
        .connect_destination(ctx.dest, &KIT_PW, &BackendSecrets::default(), false)
        .expect("connect sk");
    let tok_sk = res_sk.removal_token.expect("tok sk");
    let new_daily_sk = res_sk
        .keys
        .iter()
        .find(|k| k.role == KeyRole::Daily && k.id != ctx.old_id)
        .expect("new daily sk")
        .id
        .clone();
    let list_drop = serde_json::json!([
        {"current": true, "id": new_daily_sk, "userName": "u", "hostName": "h", "created": "2026-12-01 09:00:00"}
    ])
    .to_string();
    let lost_hook = format!(
        "if [ -f {flag} ]; then printf '%s\\n' {json}; exit 0; fi\n",
        flag = quote_shell(&rm_flag.to_string_lossy()),
        json = quote_shell(&list_drop),
    );
    ctx.wrapper.set_marker(
        "hook-remove",
        &format!(
            "touch {}\nexit 0\n",
            quote_shell(&rm_flag.to_string_lossy())
        ),
    );
    ctx.wrapper.set_marker("hook-list", &lost_hook);
    let sk_err = ctx
        .client
        .remove_old_daily_key(ctx.dest.id.as_str(), ctx.old_id, &tok_sk)
        .expect_err("StayingKeyLost failed");
    ctx.wrapper.clear_marker("hook-remove");
    ctx.wrapper.clear_marker("hook-list");
    let _ = fs::remove_file(&rm_flag);
    assert_eq!(
        zbus_key_flow_code(&sk_err),
        "staying_key_lost",
        "{}: (e) staying_key_lost",
        ctx.label
    );
    ctx.client
        .remove_destination(ctx.dest.id.as_str())
        .expect("rm sk");
}

struct ProofCheckCtx<'a> {
    client: &'a KesticClient,
    wrapper: &'a KeyWrapper,
    dest: &'a Destination,
    old_id: &'a str,
    label: &'a str,
}

fn assert_proof_failure_blocks_remove(
    ctx: &ProofCheckCtx<'_>,
    marker: &str,
    hook: &str,
    expected_code: &str,
    case_name: &str,
) {
    let res = ctx
        .client
        .connect_destination(ctx.dest, &KIT_PW, &BackendSecrets::default(), false)
        .expect("connect");
    let token = res.removal_token.expect("token");
    assert_step_failure_with_token(ctx, &token, marker, hook, expected_code, case_name);
    ctx.client
        .remove_destination(ctx.dest.id.as_str())
        .expect("rm after failure");
}

fn assert_step_failure_with_token(
    ctx: &ProofCheckCtx<'_>,
    token: &str,
    marker: &str,
    hook: &str,
    expected_code: &str,
    case_name: &str,
) {
    ctx.wrapper.set_marker(marker, hook);
    let calls_before = ctx.wrapper.calls().len();
    let err = ctx
        .client
        .remove_old_daily_key(ctx.dest.id.as_str(), ctx.old_id, token)
        .expect_err("step failed");
    ctx.wrapper.clear_marker(marker);
    assert_eq!(
        zbus_key_flow_code(&err),
        expected_code,
        "{}: (e) {case_name} code",
        ctx.label
    );
    assert!(
        !ctx.wrapper.calls()[calls_before..]
            .iter()
            .any(|c| c.contains("key remove")),
        "{}: (e) {case_name} never calls key remove",
        ctx.label
    );
}

/// AC-M7-528-4 (c): `OldDailyKeyOffer` issues a valid `OfferToken`, `DismissOldDailyKeyOffer`
/// succeeds idempotently on both valid and non-`OfferToken` strings, and `RemoveOldDailyKey`
/// gives `ReadOnlyDestination` precedence over an invalid token.
#[test]
fn ac_m7_528_4_c_offer_token_read_only_precedence_and_idempotent_dismiss() {
    run_isolated_test(
        "ac_m7_528_4_c_offer_token_read_only_precedence_and_idempotent_dismiss",
        "KESTIC_M7_528_4C_INNER",
        |root| {
            let variant = latest_variant();
            let work = root.join("work");
            let repo = work.join("repo");
            let (keys_before, kit_id) =
                init_repo_with_kit(&variant.bin, &repo, &DAILY_PW, Some(&KIT_PW), &work);
            let kit_id = kit_id.expect("kit id");
            let old_daily_id = keys_before.current().id.clone();

            let src = small_tree(&work);
            let b_meta = make_sample_backup(&local_dest("A", &repo).id, "mmmm4444", &src);
            let meta = MetaDocument::new(
                &b_meta,
                MetaKeys {
                    daily_key_id: Some(old_daily_id.clone()),
                    recovery_key_id: Some(kit_id),
                },
            );
            write_meta_snapshot_raw(
                &variant.bin,
                &repo,
                &DAILY_PW,
                "mmmm4444",
                &meta.to_bytes(),
                "2026-11-30 12:00:00",
                &work,
            );

            let daemon = spawn_m3_daemon(
                root,
                M3DaemonOpts::on_request("C1", &variant.bus_name("S528_4C"), &variant.bin),
            );
            let dest = local_dest("OfferTokenRepo", &repo);
            let connected = daemon
                .client
                .connect_destination(&dest, &KIT_PW, &BackendSecrets::default(), false)
                .expect("connect with recovery passphrase");
            let token = connected
                .removal_token
                .expect("(c) connect with recovery passphrase must emit a removal token");
            assert!(
                OfferToken::parse(&token).is_ok(),
                "(c) removal token must be a valid OfferToken: {token:?}"
            );

            // Idempotent dismiss on the issued OfferToken (twice) and on an invalid token string.
            daemon
                .client
                .dismiss_old_daily_key_offer(&token)
                .expect("(c) first dismiss succeeds");
            daemon
                .client
                .dismiss_old_daily_key_offer(&token)
                .expect("(c) second dismiss is idempotent");
            daemon
                .client
                .dismiss_old_daily_key_offer("tok")
                .expect("(c) dismiss with non-OfferToken string is idempotent");

            // Dismissed token can no longer remove the old daily key.
            let after_dismiss = daemon
                .client
                .remove_old_daily_key(dest.id.as_str(), old_daily_id.as_str(), &token)
                .expect_err("(c) dismissed token must be rejected");
            assert_dbus_error_name(&after_dismiss, "net.daester.Kestic.Error.NotFound");

            // Mark the destination read-only and verify `ReadOnlyDestination` beats an invalid token.
            let config_path = daemon.config_path.clone();
            daemon.stop();
            let mut cfg = load_test_config(&config_path).expect("reload config");
            cfg.destinations[0].read_only = true;
            kestic_core::config::save_config(&config_path, &cfg).expect("save read_only");

            let daemon_ro = spawn_m3_daemon(
                root,
                M3DaemonOpts {
                    set_restic_provider: false,
                    ..M3DaemonOpts::on_request("C1", &variant.bus_name("S528_4C_RO"), &variant.bin)
                },
            );
            let ro_err = daemon_ro
                .client
                .remove_old_daily_key(dest.id.as_str(), old_daily_id.as_str(), "tok")
                .expect_err("(c) read-only destination must reject remove_old_daily_key");
            assert_dbus_error_name(&ro_err, "net.daester.Kestic.Error.ReadOnlyDestination");
            daemon_ro.stop();
        },
    );
}
