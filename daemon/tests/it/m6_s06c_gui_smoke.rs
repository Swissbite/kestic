// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S06c offscreen GUI smoke tests against an in-process daemon on an isolated session bus:
//! tray «Restore Files…» without a destination (`AC-M6-06-6`), welcome connect wizard and
//! post-connect routing (`AC-M6-06-8`), old-daily-key removal dialog (`AC-M6-06-9`), and
//! read-only destination UI (`AC-M6-06-10`).

use crate::common;

use common::m3::{M3Rig, StdFakes, latest_variant, restic_repo_cmd};
use common::m4::{RawSnapshot, small_tree, write_snapshot};
use common::run_isolated_test;
use kestic_core::excludes::Source;
use kestic_core::keys::list::KeyList;
use kestic_core::keys::recovery_kit::new_kit_passphrase;
use kestic_core::meta_snapshot::{MetaDocument, MetaKeys};
use kestic_core::model::{Backup, BackupId, DestinationId};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::delayed_daemon::DelayedDaemon;
use kestic_test_support::password::strong_password;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Stdio;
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
            let rig = M3Rig::start_on(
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
                let rig = M3Rig::start_on(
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
                let rig = M3Rig::start_on(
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
                let rig = M3Rig::start_on(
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
