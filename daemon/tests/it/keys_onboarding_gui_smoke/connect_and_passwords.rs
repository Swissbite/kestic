// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! New-computer connect, welcome routing, old daily-key dialog, read-only destination,
//! locked password-store unlock, and change-repository-password GUI smoke tests.

use crate::common;
use common::daemon_rig::{DaemonRig, TestDaemonOpts, daemon_paths, spawn_test_daemon};
use common::fakes::{LockableSecretStore, StdFakes};
use common::fixtures::{RawSnapshot, add_local_destination, small_tree, write_snapshot};
use common::isolation::{latest_variant, restic_variants_latest};
use common::restic_spy::restic_repo_cmd;
use common::{
    find_kestic_binary, isolated_secret_store, restic_binaries_latest, run_isolated_test,
    run_isolated_test_with_keyring,
};
use kestic_core::config::{AppConfig, save_config};
use kestic_core::destination::credentials::BackendCredentials;
use kestic_core::destination::{DestinationSetupMode, setup_destination};
use kestic_core::keys::list::KeyList;
use kestic_core::keys::recovery_kit::new_kit_passphrase;
use kestic_core::meta_snapshot::{MetaDocument, MetaKeys};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationId, DestinationKind, ResticProvider, RunStatus,
    Source,
};
use kestic_core::provider::resolve_and_check;
use kestic_core::restic::quote_shell;
use kestic_core::secrets::{SecretKind, SecretStore, SecretValue};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::config::load_config;
use kestic_test_support::delayed_daemon::DelayedDaemon;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use kestic_test_support::password::strong_password;
use kestic_test_support::tools::write_executable;
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use time::macros::datetime;

const HOLD_CAP: Duration = Duration::from_secs(30);

fn start_gated_connect_daemon(
    dbus_addr: &str,
    front: &str,
    back: &str,
    hold_file: std::path::PathBuf,
) -> DelayedDaemon {
    DelayedDaemon::start_gated(dbus_addr, front, back, move |member, _| {
        if matches!(
            member,
            "ConnectDestination" | "ActivateRecoveryKit" | "RemoveOldDailyKey"
        ) {
            DelayedDaemon::hold_until_removed(&hold_file, HOLD_CAP);
        }
    })
}

fn init_local_repo(restic: &Path, repo: &Path, password: &str) {
    fs::create_dir_all(repo).expect("create repo dir");
    let cache = repo.with_extension("cache");
    let mut cmd = restic_repo_cmd(restic, repo, password, &cache);
    let out = cmd.arg("init").output().expect("restic init");
    assert!(
        out.status.success(),
        "restic init failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn add_key_with_passphrase(restic: &Path, repo: &Path, existing_pw: &str, new_pw: &str) {
    let pw_file = repo.with_extension("new-pw.txt");
    fs::write(&pw_file, format!("{new_pw}\n")).expect("write new-pw");
    let cache = repo.with_extension("cache");
    let mut cmd = restic_repo_cmd(restic, repo, existing_pw, &cache);
    cmd.args(["key", "add", "--new-password-file"])
        .arg(&pw_file);
    let out = cmd.output().expect("restic key add");
    let _ = fs::remove_file(&pw_file);
    assert!(
        out.status.success(),
        "restic key add failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn list_keys(restic: &Path, repo: &Path, password: &str) -> KeyList {
    let cache = repo.with_extension("cache");
    let mut cmd = restic_repo_cmd(restic, repo, password, &cache);
    cmd.args(["key", "list", "--json"]);
    let out = cmd.output().expect("restic key list");
    assert!(
        out.status.success(),
        "restic key list failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    KeyList::parse(&String::from_utf8_lossy(&out.stdout)).expect("parse key list")
}

fn write_meta_doc(
    restic: &Path,
    repo: &Path,
    password: &str,
    host: &str,
    backup_id: &str,
    source: &Path,
    keys: MetaKeys,
) {
    let mut backup = Backup::new(
        "Documents",
        Source::folder(source.to_path_buf()),
        DestinationId::parse("22222222").expect("dest id"),
    )
    .expect("backup");
    backup.id = BackupId::parse(backup_id).expect("backup id");
    let doc = MetaDocument::new(&backup, keys);
    let payload = serde_json::to_vec(&doc).expect("meta json");
    let cache = repo.with_extension("cache");
    let mut cmd = restic_repo_cmd(restic, repo, password, &cache);
    cmd.args([
        "backup",
        "--stdin",
        "--stdin-filename",
        "kestic-meta.json",
        "--tag",
        &format!("kestic-meta:{backup_id}"),
        "--host",
        host,
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .stderr(Stdio::piped());
    let mut child = cmd.spawn().expect("spawn meta backup");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(&payload)
        .expect("write meta");
    let out = child.wait_with_output().expect("meta output");
    assert!(
        out.status.success(),
        "meta backup failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn write_kestic_backup_snapshot(
    restic: &Path,
    repo: &Path,
    password: &str,
    root: &Path,
    host: &str,
    backup_id: &str,
) {
    let tree = small_tree(root);
    let tag = format!("kestic:{backup_id}");
    let cache = repo.with_extension("cache");
    let mut cmd = restic_repo_cmd(restic, repo, password, &cache);
    cmd.args(["backup", "--tag", &tag, "--host", host])
        .arg(&tree);
    let out = cmd.output().expect("restic backup");
    assert!(
        out.status.success(),
        "restic backup failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let keys = list_keys(restic, repo, password);
    let daily_id = keys.entries().first().map(|k| k.id.clone());
    write_meta_doc(
        restic,
        repo,
        password,
        host,
        backup_id,
        &tree,
        MetaKeys {
            daily_key_id: daily_id,
            recovery_key_id: None,
        },
    );
}

fn chmod_recursive_ro(dir: &Path, read_only: bool) {
    let mode = if read_only { 0o555 } else { 0o755 };
    let file_mode = if read_only { 0o444 } else { 0o644 };
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                chmod_recursive_ro(&p, read_only);
                let _ = fs::set_permissions(&p, fs::Permissions::from_mode(mode));
            } else {
                let _ = fs::set_permissions(&p, fs::Permissions::from_mode(file_mode));
            }
        }
    }
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(mode));
}

/// AC-M6-06-6 (b, c): `--show-restore` without a configured destination opens «Connect Existing
/// Backup…» and lands in «Restore» showing all snapshots (even without Kestic tag).
#[test]
fn ac_m6_06_6_gui_tray_restore_without_destination() {
    run_isolated_test(
        "ac_m6_06_6_gui_tray_restore_without_destination",
        "KESTIC_M6_06_6_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            let back = format!("{KESTIC_BUS_NAME}.RealTray");
            let rig = DaemonRig::start_on(
                root,
                &variant,
                "",
                &back,
                datetime!(2026-12-01 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let hold_file = root.join("hold-gate");
            let hold_str = hold_file.to_string_lossy().into_owned();
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let _stand_in =
                start_gated_connect_daemon(&dbus_addr, KESTIC_BUS_NAME, &back, hold_file);
            let repo = root.join("untagged-repo");
            let password = strong_password();
            init_local_repo(&variant.bin, &repo, &password);
            write_snapshot(
                &variant.bin,
                &repo,
                &password,
                root,
                &RawSnapshot {
                    tag: "daily",
                    time: "2026-11-20 12:00:00",
                    host: "old-laptop",
                },
            );

            let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
            let smoke = kestic_test_support::gui::SmokeContext {
                kestic_bin: &common::find_kestic_binary(),
                iso: &iso,
                dbus_addr: &dbus_addr,
            };
            let folder = repo.to_string_lossy();
            smoke.run_with_env(
                "m6-connect-tray-restore",
                "wide",
                "en",
                "target/smoke-artifacts/m6-connect-tray-restore-wide-en.png",
                &["--show-restore"],
                &[
                    ("KESTIC_SMOKE_FOLDER", &folder),
                    ("KESTIC_SMOKE_REPO_PASSWORD", &password),
                    ("KESTIC_SMOKE_HOLD_FILE", &hold_str),
                ],
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M6-06-8 (a, b): Welcome «Connect Existing Backup…» asks «Where is your existing backup?»
/// and routes to Overview «Backups found on ‹NAS›» when the destination has Kestic backups of
/// other hosts.
#[test]
fn ac_m6_06_8_gui_welcome_connect_and_routing() {
    run_isolated_test(
        "ac_m6_06_8_gui_welcome_connect_and_routing",
        "KESTIC_M6_06_8_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            for (lang, sub) in [("en", "en"), ("de", "de")] {
                let sub_root = root.join(sub);
                fs::create_dir_all(&sub_root).expect("sub_root");
                let back = format!("{KESTIC_BUS_NAME}.RealWelcome_{sub}");
                let front = format!("{KESTIC_BUS_NAME}.FrontWelcome_{sub}");
                let rig = DaemonRig::start_on(
                    &sub_root,
                    &variant,
                    "",
                    &back,
                    datetime!(2026-12-01 10:00:00 UTC),
                    |o| o.enable_scheduler = false,
                );
                let hold_file = sub_root.join("hold-gate");
                let hold_str = hold_file.to_string_lossy().into_owned();
                let dbus_addr =
                    std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
                let _stand_in = start_gated_connect_daemon(&dbus_addr, &front, &back, hold_file);
                let repo = sub_root.join("other-host-repo");
                let password = strong_password();
                init_local_repo(&variant.bin, &repo, &password);
                write_kestic_backup_snapshot(
                    &variant.bin,
                    &repo,
                    &password,
                    &sub_root,
                    "old-workstation",
                    "33333333",
                );

                let iso = kestic_test_support::gui::IsolatedEnv::adopt(&sub_root);
                let smoke = kestic_test_support::gui::SmokeContext {
                    kestic_bin: &common::find_kestic_binary(),
                    iso: &iso,
                    dbus_addr: &dbus_addr,
                };
                let folder = repo.to_string_lossy();
                smoke.run_with_env(
                    "m6-connect-welcome-found",
                    "wide",
                    lang,
                    &format!("target/smoke-artifacts/m6-connect-welcome-found-wide-{lang}.png"),
                    &["--bus-name", &front, "--no-autostart"],
                    &[
                        ("KESTIC_SMOKE_FOLDER", &folder),
                        ("KESTIC_SMOKE_REPO_PASSWORD", &password),
                        ("KESTIC_SMOKE_HOLD_FILE", &hold_str),
                    ],
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M6-06-9 (a, b, c): Connecting with a recovery passphrase opens the old-daily-key removal
/// dialog with keys, warning, and «Keep» as the default button; wired to `RemoveOldDailyKey` and
/// `DismissOldDailyKeyOffer`.
#[test]
fn ac_m6_06_9_gui_old_daily_key_dialog() {
    run_isolated_test(
        "ac_m6_06_9_gui_old_daily_key_dialog",
        "KESTIC_M6_06_9_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            for (action, lang) in [("keep", "en"), ("remove", "de")] {
                let sub_root = root.join(action);
                fs::create_dir_all(&sub_root).expect("sub_root");
                let back = format!("{KESTIC_BUS_NAME}.RealOffer_{action}");
                let front = format!("{KESTIC_BUS_NAME}.FrontOffer_{action}");
                let rig = DaemonRig::start_on(
                    &sub_root,
                    &variant,
                    "",
                    &back,
                    datetime!(2026-12-01 10:00:00 UTC),
                    |o| o.enable_scheduler = false,
                );
                let hold_file = sub_root.join("hold-gate");
                let hold_str = hold_file.to_string_lossy().into_owned();
                let dbus_addr =
                    std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
                let _stand_in = start_gated_connect_daemon(&dbus_addr, &front, &back, hold_file);
                let repo = sub_root.join("recovery-repo");
                let daily_pw = strong_password();
                let recovery_pw = new_kit_passphrase().expect("kit passphrase");
                init_local_repo(&variant.bin, &repo, &daily_pw);
                add_key_with_passphrase(&variant.bin, &repo, &daily_pw, &recovery_pw);
                let keys_before = list_keys(&variant.bin, &repo, &recovery_pw);
                assert_eq!(keys_before.entries().len(), 2, "precondition: 2 keys");
                let recovery_key_id = keys_before.current().id.clone();
                let daily_key_id = keys_before
                    .entries()
                    .iter()
                    .find(|k| k.id != recovery_key_id)
                    .expect("daily key")
                    .id
                    .clone();
                let dummy_src = small_tree(&sub_root);
                write_meta_doc(
                    &variant.bin,
                    &repo,
                    &recovery_pw,
                    "old-workstation",
                    "44444444",
                    &dummy_src,
                    MetaKeys {
                        daily_key_id: Some(daily_key_id),
                        recovery_key_id: Some(recovery_key_id),
                    },
                );

                let iso = kestic_test_support::gui::IsolatedEnv::adopt(&sub_root);
                let smoke = kestic_test_support::gui::SmokeContext {
                    kestic_bin: &common::find_kestic_binary(),
                    iso: &iso,
                    dbus_addr: &dbus_addr,
                };
                let folder = repo.to_string_lossy();
                smoke.run_with_env(
                    "m6-connect-recovery-key-offer",
                    "wide",
                    lang,
                    &format!("target/smoke-artifacts/m6-connect-key-offer-{action}-{lang}.png"),
                    &["--bus-name", &front, "--no-autostart"],
                    &[
                        ("KESTIC_SMOKE_FOLDER", &folder),
                        ("KESTIC_SMOKE_REPO_PASSWORD", &recovery_pw),
                        ("KESTIC_SMOKE_KEY_ACTION", action),
                        ("KESTIC_SMOKE_HOLD_FILE", &hold_str),
                    ],
                );
                let keys_after = list_keys(&variant.bin, &repo, &recovery_pw);
                if action == "keep" {
                    assert_eq!(
                        keys_after.entries().len(),
                        3,
                        "AC-M6-06-9: Keep kept old daily key + new daily key + recovery key"
                    );
                } else {
                    assert_eq!(
                        keys_after.entries().len(),
                        2,
                        "AC-M6-06-9: RemoveOldDailyKey removed old daily key"
                    );
                }
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M6-06-10 (b): Read-only destination UI shows «Read-only» / «Nur lesen» status, read-only
/// notice on recovery-passphrase connect, and disables write actions without «Kit missing».
#[test]
fn ac_m6_06_10_gui_read_only_destination() {
    run_isolated_test(
        "ac_m6_06_10_gui_read_only_destination",
        "KESTIC_M6_06_10_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let variant = latest_variant();
            for lang in ["en", "de"] {
                let sub_root = root.join(lang);
                fs::create_dir_all(&sub_root).expect("sub_root");
                let back = format!("{KESTIC_BUS_NAME}.RealRO_{lang}");
                let front = format!("{KESTIC_BUS_NAME}.FrontRO_{lang}");
                let rig = DaemonRig::start_on(
                    &sub_root,
                    &variant,
                    "",
                    &back,
                    datetime!(2026-12-01 10:00:00 UTC),
                    |o| o.enable_scheduler = false,
                );
                let hold_file = sub_root.join("hold-gate");
                let hold_str = hold_file.to_string_lossy().into_owned();
                let dbus_addr =
                    std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
                let _stand_in = start_gated_connect_daemon(&dbus_addr, &front, &back, hold_file);
                let repo = sub_root.join("ro-repo");
                let recovery_pw = new_kit_passphrase().expect("kit passphrase");
                init_local_repo(&variant.bin, &repo, &recovery_pw);
                chmod_recursive_ro(&repo, true);

                let iso = kestic_test_support::gui::IsolatedEnv::adopt(&sub_root);
                let smoke = kestic_test_support::gui::SmokeContext {
                    kestic_bin: &common::find_kestic_binary(),
                    iso: &iso,
                    dbus_addr: &dbus_addr,
                };
                let folder = repo.to_string_lossy();
                smoke.run_with_env(
                    "m6-connect-read-only",
                    "wide",
                    lang,
                    &format!("target/smoke-artifacts/m6-connect-read-only-wide-{lang}.png"),
                    &["--bus-name", &front, "--no-autostart"],
                    &[
                        ("KESTIC_SMOKE_FOLDER", &folder),
                        ("KESTIC_SMOKE_REPO_PASSWORD", &recovery_pw),
                        ("KESTIC_SMOKE_HOLD_FILE", &hold_str),
                    ],
                );
                chmod_recursive_ro(&repo, false);
                rig.daemon.stop();
            }
        },
    );
}

#[test]
fn ac_m6_11_3_b_c_gui_unlock_resumes_blocked_backup() {
    run_isolated_test_with_keyring(
        "ac_m6_11_3_b_c_gui_unlock_resumes_blocked_backup",
        "KESTIC_M6_S11_GUI_UNLOCK_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let (_, restic_bin) = restic_binaries_latest()
                .into_iter()
                .next()
                .expect("restic binary");

            let repo_dir = root.join("repo");
            let src_dir = root.join("src");
            fs::create_dir_all(&repo_dir).expect("mkdir repo");
            fs::create_dir_all(&src_dir).expect("mkdir src");
            fs::write(src_dir.join("file.txt"), "hello").expect("write source file");

            let dest =
                Destination::new("Local", DestinationKind::Local { path: repo_dir }).expect("dest");
            let backup = Backup::new("Documents", Source::folder(&src_dir), dest.id.clone())
                .expect("backup");
            let backup_id = backup.id.to_string();

            let store = Arc::new(LockableSecretStore::new(false));
            let pw = SecretValue::from_str_secret(strong_password());
            let resolved = resolve_and_check(&ResticProvider::Custom {
                path: restic_bin.clone(),
            })
            .expect("resolve restic");
            let env =
                common::TempResticEnv::new(root, time::macros::datetime!(2026-12-01 10:00:00 UTC));
            let runtime = env.runtime(&resolved, store.as_ref());
            setup_destination(
                &dest,
                DestinationSetupMode::InitNew,
                &pw,
                &BackendCredentials::none(),
                &runtime,
            )
            .expect("init repo");

            store.locked.store(true, Ordering::SeqCst);

            let mut cfg = AppConfig::default();
            cfg.destinations.push(dest);
            cfg.backups.push(backup);
            save_config(&daemon_paths(root, "").0, &cfg).expect("save config");

            let bus_name = "net.daester.KesticM6S11Unlock";
            let daemon = spawn_test_daemon(
                root,
                TestDaemonOpts {
                    secret_store: Some(store),
                    ..TestDaemonOpts::on_request("", bus_name, &restic_bin)
                },
            );

            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            SmokeContext {
                kestic_bin: &find_kestic_binary(),
                iso: &IsolatedEnv::adopt(root),
                dbus_addr: &dbus_addr,
            }
            .run_with_env(
                "m6-secret-store-unlock",
                "wide",
                "en",
                "target/smoke-artifacts/m6-secret-store-unlock-wide-en.png",
                &["--bus-name", bus_name, "--no-autostart"],
                &[("KESTIC_TEST_BACKUP_ID", &backup_id)],
            );

            // (c) Verify the resumed backup actually ran and succeeded in the daemon.
            wait_until_within(Duration::from_secs(20), "resumed backup finished", || {
                daemon.client.get_state().is_ok_and(|st| {
                    st.backups
                        .iter()
                        .find(|b| b.backup.id.as_str() == backup_id)
                        .is_some_and(|b| {
                            b.last_run
                                .as_ref()
                                .is_some_and(|r| r.status() == RunStatus::Ok)
                        })
                })
            });
            let state = daemon.client.get_state().expect("get_state after unlock");
            let summary = state
                .backups
                .iter()
                .find(|b| b.backup.id.as_str() == backup_id)
                .expect("backup summary");
            assert_eq!(
                summary
                    .last_run
                    .as_ref()
                    .map(kestic_core::model::Run::status),
                Some(RunStatus::Ok),
                "(c) blocked backup must complete with Ok after unlock"
            );

            daemon.stop();
        },
    );
}

fn opens_repo(bin: &Path, repo: &Path, cache: &Path, password: &str) -> Option<i32> {
    Command::new(bin)
        .args(["-r", repo.to_str().unwrap(), "snapshots", "--json"])
        .env("RESTIC_PASSWORD", password)
        .env("RESTIC_CACHE_DIR", cache)
        .status()
        .expect("run restic snapshots")
        .code()
}

fn write_gui_smoke_restic(work: &Path, bin: &Path) -> PathBuf {
    let script = work.join("gui-smoke-restic");
    write_executable(
        &script,
        &format!(
            "#!/bin/sh\n\
             hit() {{\n\
             \x20 touch \"$1\"\n\
             \x20 i=0; while [ ! -f \"$2\" ] && [ $i -lt 300 ]; do sleep 0.05; i=$((i+1)); done\n\
             }}\n\
             case \" $* \" in\n\
             \x20 *\" key add \"*) [ -f {w}/arm-key ] && hit {w}/in-key {w}/rel-key ;;\n\
             \x20 *\" list locks \"*) [ -f {w}/arm-unlock ] && hit {w}/in-unlock {w}/rel-unlock ;;\n\
             \x20 *\" key remove \"*) [ -f {w}/fail-remove ] && exit 1 ;;\n\
             esac\n\
             exec {bin} \"$@\"\n",
            w = quote_shell(&work.to_string_lossy()),
            bin = quote_shell(&bin.to_string_lossy()),
        ),
    );
    script
}

fn verify_blocked_restic_unavailable_reason(
    root: &Path,
    variant_bin: &Path,
    smoke: &SmokeContext<'_>,
) {
    let work = root.join("gui-blocked");
    fs::create_dir_all(&work).expect("work");
    let bus_setup = "net.daester.KesticM7S386BlkSetup";
    let d_setup = spawn_test_daemon(
        root,
        TestDaemonOpts::on_request("gui-blocked", bus_setup, variant_bin),
    );
    let repo = work.join("repo");
    let (dest, _) = add_local_destination(&d_setup.client, variant_bin, &repo, "NoRestic", |_| {});
    let cfg_path = d_setup.config_path.clone();
    d_setup.stop();

    let missing_bin = work.join("does-not-exist-restic");
    let mut cfg = load_config(&cfg_path).expect("cfg");
    cfg.restic_provider = ResticProvider::Custom {
        path: missing_bin.clone(),
    };
    save_config(&cfg_path, &cfg).expect("save missing restic");

    let bus_blk = "net.daester.KesticM7S386Blk";
    let d_blk = spawn_test_daemon(
        root,
        TestDaemonOpts {
            set_restic_provider: false,
            ..TestDaemonOpts::on_request("gui-blocked", bus_blk, &missing_bin)
        },
    );
    smoke.run_with_env(
        "m6-kit-change-password",
        "wide",
        "en",
        &work.join("blocked.png").to_string_lossy(),
        &["--bus-name", bus_blk, "--no-autostart"],
        &[
            ("KESTIC_SMOKE_DEST_ID", dest.id.as_str()),
            ("KESTIC_SMOKE_BLOCKED_ONLY", "1"),
        ],
    );
    d_blk.stop();
}

/// AC-M7-386-7 (a)-(d): Wide EN + Narrow DE offscreen smoke test covering disabled hints
/// (`read_only`, `password_via_env`, `passwordRejected`, `blocking_kind` with 0 backups,
/// `unlocking`), ShowCommand + Esc stacking, S38 validation + 1024-byte error, `Tab`/`Shift+Tab`/
/// `Enter` navigation, `Accessible.name`, busy-lock (`Esc` + `Alt+Left`), secret clearing,
/// specific `password_in_use` error without leaking into `last_action_error`, happy path (with kit
/// still valid!), partial `old_daily_key_kept` banner + `RemoveKey` cleanup, and screenshots.
fn add_rejected_destination_with_pw(
    daemon: &common::daemon_rig::TestDaemon,
    bin: &Path,
    work: &Path,
) -> (kestic_core::model::Destination, String) {
    let repo_rej = work.join("repo-rej");
    let (dest_rej, real_pw) =
        add_local_destination(&daemon.client, bin, &repo_rej, "Wrong-Pw", |_| {});
    let src_rej = work.join("src-rej");
    fs::create_dir_all(&src_rej).expect("src");
    fs::write(src_rej.join("a.txt"), "hello").expect("file");
    let b_rej =
        Backup::new("RejDocs", Source::folder(&src_rej), dest_rej.id.clone()).expect("backup");
    let b_rej_id = daemon.client.add_backup(&b_rej).expect("add backup");
    isolated_secret_store()
        .set_secret(
            &dest_rej.id,
            &SecretKind::Repo,
            &SecretValue::from_str_secret(strong_password()),
        )
        .expect("corrupt pw for dest_rej");
    let rej_run = daemon
        .client
        .start_backup(&b_rej_id)
        .expect("start failing backup");
    wait_until_within(
        Duration::from_secs(20),
        "dest_rej password rejected",
        || {
            daemon
                .client
                .get_run_detail(&rej_run)
                .is_ok_and(|d| d.run.status() == RunStatus::Error)
        },
    );
    (dest_rej, real_pw)
}

fn add_rejected_destination(
    daemon: &common::daemon_rig::TestDaemon,
    bin: &Path,
    work: &Path,
) -> kestic_core::model::Destination {
    add_rejected_destination_with_pw(daemon, bin, work).0
}

#[test]
fn ac_m7_386_7_gui_change_repo_password_dialog_and_screenshots() {
    run_isolated_test(
        "ac_m7_386_7_gui_change_repo_password_dialog_and_screenshots",
        "KESTIC_M7_386_GUI_INNER",
        |root| {
            let variant = restic_variants_latest().into_iter().next().expect("restic");
            let work = root.join("gui");
            fs::create_dir_all(&work).expect("work");
            let wrapper = write_gui_smoke_restic(&work, &variant.bin);
            let bus = "net.daester.KesticM7S386Gui";
            let daemon = spawn_test_daemon(root, TestDaemonOpts::on_request("gui", bus, &wrapper));

            // 1) Main writable destination with recovery kit.
            let repo_main = work.join("repo-main");
            let (dest_main, pw_main) =
                add_local_destination(&daemon.client, &variant.bin, &repo_main, "NAS-Main", |_| {});
            let kit_pw = strong_password();
            daemon
                .client
                .activate_recovery_kit(dest_main.id.as_str(), &kit_pw, true, "")
                .expect("activate kit");

            // 2) Read-only, password_via_env, and passwordRejected destinations.
            let repo_ro = work.join("repo-ro");
            let (dest_ro, _) =
                add_local_destination(&daemon.client, &variant.bin, &repo_ro, "Archive-RO", |_| {});
            let repo_env = work.join("repo-env");
            let (dest_env, _) = add_local_destination(
                &daemon.client,
                &variant.bin,
                &repo_env,
                "Legacy-Env",
                |_| {},
            );
            let dest_rej = add_rejected_destination(&daemon, &variant.bin, &work);

            let cfg_path = daemon.config_path.clone();
            daemon.stop();

            let mut cfg = load_config(&cfg_path).expect("cfg");
            for d in &mut cfg.destinations {
                if d.id == dest_ro.id {
                    d.read_only = true;
                }
                if d.id == dest_env.id {
                    d.password_via_env = true;
                }
            }
            save_config(&cfg_path, &cfg).expect("save flags");

            let bus2 = "net.daester.KesticM7S386GuiRun";
            let daemon = spawn_test_daemon(root, TestDaemonOpts::on_request("gui", bus2, &wrapper));
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let iso = IsolatedEnv::adopt(root);
            let smoke = SmokeContext {
                kestic_bin: &find_kestic_binary(),
                iso: &iso,
                dbus_addr: &dbus_addr,
            };

            let new_pw_en = strong_password();
            let new_pw_en_partial = strong_password();
            let fail_remove = work.join("fail-remove");
            let fail_remove_str = fail_remove.to_string_lossy().into_owned();
            let gate_dir_str = work.to_string_lossy().into_owned();

            // Run 1: Wide EN (exercises disabled hints, unlocking, a11y, Tab/Shift+Tab/Return,
            // busy lock + Esc/Alt+Left, happy path, partial warning, pending banner + RemoveKey).
            smoke.run_with_env(
                "m6-kit-change-password",
                "wide",
                "en",
                "target/smoke-artifacts/m7-change-repo-password-wide-en.png",
                &["--bus-name", bus2, "--no-autostart"],
                &[
                    ("KESTIC_SMOKE_DEST_ID", dest_main.id.as_str()),
                    ("KESTIC_SMOKE_RO_DEST_ID", dest_ro.id.as_str()),
                    ("KESTIC_SMOKE_ENV_DEST_ID", dest_env.id.as_str()),
                    ("KESTIC_SMOKE_REJ_DEST_ID", dest_rej.id.as_str()),
                    ("KESTIC_SMOKE_GATE_DIR", &gate_dir_str),
                    ("KESTIC_SMOKE_CURRENT_PW", &pw_main),
                    ("KESTIC_SMOKE_NEW_PW", &new_pw_en),
                    ("KESTIC_SMOKE_NEW_PW2", &new_pw_en_partial),
                    ("KESTIC_SMOKE_FAIL_REMOVE", &fail_remove_str),
                ],
            );

            let cache = work.join("cache");
            assert_eq!(
                opens_repo(&variant.bin, &repo_main, &cache, &pw_main),
                Some(12),
                "EN smoke: initial password rejected"
            );
            assert_eq!(
                opens_repo(&variant.bin, &repo_main, &cache, &new_pw_en),
                Some(12),
                "EN smoke: intermediate password removed via RemoveKey"
            );
            assert_eq!(
                opens_repo(&variant.bin, &repo_main, &cache, &new_pw_en_partial),
                Some(0),
                "EN smoke: latest password active"
            );
            assert_eq!(
                opens_repo(&variant.bin, &repo_main, &cache, &kit_pw),
                Some(0),
                "EN smoke: recovery kit stayed valid"
            );

            // Run 2: Narrow DE (produces narrow German dialog + pending banner screenshots).
            let new_pw_de = strong_password();
            let new_pw_de_partial = strong_password();
            smoke.run_with_env(
                "m6-kit-change-password",
                "narrow",
                "de",
                "target/smoke-artifacts/m7-change-repo-password-narrow-de.png",
                &["--bus-name", bus2, "--no-autostart"],
                &[
                    ("KESTIC_SMOKE_DEST_ID", dest_main.id.as_str()),
                    ("KESTIC_SMOKE_RO_DEST_ID", dest_ro.id.as_str()),
                    ("KESTIC_SMOKE_ENV_DEST_ID", dest_env.id.as_str()),
                    ("KESTIC_SMOKE_REJ_DEST_ID", dest_rej.id.as_str()),
                    ("KESTIC_SMOKE_GATE_DIR", &gate_dir_str),
                    ("KESTIC_SMOKE_CURRENT_PW", &new_pw_en_partial),
                    ("KESTIC_SMOKE_NEW_PW", &new_pw_de),
                    ("KESTIC_SMOKE_NEW_PW2", &new_pw_de_partial),
                    ("KESTIC_SMOKE_FAIL_REMOVE", &fail_remove_str),
                ],
            );

            assert_eq!(
                opens_repo(&variant.bin, &repo_main, &cache, &new_pw_de_partial),
                Some(0),
                "DE smoke: final password active"
            );
            assert_eq!(
                opens_repo(&variant.bin, &repo_main, &cache, &kit_pw),
                Some(0),
                "DE smoke: recovery kit stayed valid"
            );
            daemon.stop();

            // Run 3: `blocking_kind === "restic_unavailable"` with 0 backups still shows visible reason.
            verify_blocked_restic_unavailable_reason(root, &variant.bin, &smoke);
        },
    );
}

#[test]
fn ac_m19_844_gui_update_saved_password_flows() {
    run_isolated_test(
        "ac_m19_844_gui_update_saved_password_flows",
        "KESTIC_M19_844_GUI_INNER",
        |root| {
            let variant = restic_variants_latest().into_iter().next().expect("restic");
            let work = root.join("gui-844");
            fs::create_dir_all(&work).expect("work");
            let wrapper = write_gui_smoke_restic(&work, &variant.bin);
            let bus = "net.daester.KesticM19S844Gui";
            let daemon = spawn_test_daemon(root, TestDaemonOpts::on_request("gui", bus, &wrapper));

            let repo_main = work.join("repo-main");
            let (dest_main, _pw_main) =
                add_local_destination(&daemon.client, &variant.bin, &repo_main, "NAS-Main", |_| {});
            let repo_ro = work.join("repo-ro");
            let (dest_ro, _) =
                add_local_destination(&daemon.client, &variant.bin, &repo_ro, "Archive-RO", |_| {});
            let repo_env = work.join("repo-env");
            let (dest_env, _) = add_local_destination(
                &daemon.client,
                &variant.bin,
                &repo_env,
                "Legacy-Env",
                |_| {},
            );
            let (dest_rej, rej_real_pw) =
                add_rejected_destination_with_pw(&daemon, &variant.bin, &work);

            let cfg_path = daemon.config_path.clone();
            daemon.stop();

            let mut cfg = load_config(&cfg_path).expect("cfg");
            for d in &mut cfg.destinations {
                if d.id == dest_ro.id {
                    d.read_only = true;
                }
                if d.id == dest_env.id {
                    d.password_via_env = true;
                }
            }
            save_config(&cfg_path, &cfg).expect("save flags");

            let bus2 = "net.daester.KesticM19S844GuiRun";
            let daemon = spawn_test_daemon(root, TestDaemonOpts::on_request("gui", bus2, &wrapper));
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let iso = IsolatedEnv::adopt(root);
            let smoke = SmokeContext {
                kestic_bin: &find_kestic_binary(),
                iso: &iso,
                dbus_addr: &dbus_addr,
            };
            let new_pw = strong_password();

            smoke.run_with_env(
                "m19-844-update-password",
                "wide",
                "en",
                "target/smoke-artifacts/m19-844-wide-en.png",
                &["--bus-name", bus2, "--no-autostart"],
                &[
                    ("KESTIC_SMOKE_DEST_ID", dest_main.id.as_str()),
                    ("KESTIC_SMOKE_RO_DEST_ID", dest_ro.id.as_str()),
                    ("KESTIC_SMOKE_ENV_DEST_ID", dest_env.id.as_str()),
                    ("KESTIC_SMOKE_REJ_DEST_ID", dest_rej.id.as_str()),
                    ("KESTIC_SMOKE_NEW_PW", &new_pw),
                ],
            );

            smoke.run_with_env(
                "m19-844-update-password",
                "narrow",
                "de",
                "target/smoke-artifacts/m19-844-narrow-de.png",
                &["--bus-name", bus2, "--no-autostart"],
                &[
                    ("KESTIC_SMOKE_DEST_ID", dest_main.id.as_str()),
                    ("KESTIC_SMOKE_RO_DEST_ID", dest_ro.id.as_str()),
                    ("KESTIC_SMOKE_ENV_DEST_ID", dest_env.id.as_str()),
                    ("KESTIC_SMOKE_REJ_DEST_ID", dest_rej.id.as_str()),
                    ("KESTIC_SMOKE_NEW_PW", &new_pw),
                    ("KESTIC_SMOKE_REJ_VALID_PW", &rej_real_pw),
                ],
            );

            let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
                .parent()
                .expect("workspace root");
            for path in [
                "target/smoke-artifacts/m19-844-wide-en.png",
                "target/smoke-artifacts/m19-844-security-wide-en.png",
                "target/smoke-artifacts/m19-844-change-pw-error-wide-en.png",
                "target/smoke-artifacts/m19-844-edit-connect-wide-en.png",
                "target/smoke-artifacts/m19-844-narrow-de.png",
                "target/smoke-artifacts/m19-844-security-narrow-de.png",
                "target/smoke-artifacts/m19-844-change-pw-error-narrow-de.png",
                "target/smoke-artifacts/m19-844-edit-connect-narrow-de.png",
            ] {
                assert!(
                    workspace_root.join(path).exists(),
                    "AC-M19-844-1: expected screenshot on disk: {path}"
                );
            }

            daemon.stop();
        },
    );
}
