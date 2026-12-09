// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M7-#386 (`AC-M7-386-7`): offscreen GUI smoke tests for «Change Repository Password…» under
//! Security on `DestinationDetailPage` and `ChangeRepoPasswordDialog.qml` in Wide EN and Narrow
//! DE, including real restic verification, disabled hints (`read_only`, `password_via_env`),
//! live S38 validation, Esc/secret-clearing, partial-success banner + `RemoveKey` cleanup, and
//! screenshots under `target/smoke-artifacts/`.

use crate::common;

use common::isolated_secret_store;
use common::m3::{M3DaemonOpts, add_local_destination, restic_variants_latest, spawn_m3_daemon};
use common::{find_kestic_binary, run_isolated_test};
use kestic_core::config::save_config;
use kestic_core::model::{Backup, ResticProvider, RunStatus, Source};
use kestic_core::restic::{SECRET_KIND_REPO, quote_shell};
use kestic_core::secrets::{SecretStore, SecretValue};
use kestic_test_support::config::load_config;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use kestic_test_support::password::strong_password;
use kestic_test_support::tools::write_executable;
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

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
    let d_setup = spawn_m3_daemon(
        root,
        M3DaemonOpts::on_request("gui-blocked", bus_setup, variant_bin),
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
    let d_blk = spawn_m3_daemon(
        root,
        M3DaemonOpts {
            set_restic_provider: false,
            ..M3DaemonOpts::on_request("gui-blocked", bus_blk, &missing_bin)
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
    drop(d_blk);
}

/// AC-M7-386-7 (a)-(d): Wide EN + Narrow DE offscreen smoke test covering disabled hints
/// (`read_only`, `password_via_env`, `passwordRejected`, `blocking_kind` with 0 backups,
/// `unlocking`), ShowCommand + Esc stacking, S38 validation + 1024-byte error, `Tab`/`Shift+Tab`/
/// `Enter` navigation, `Accessible.name`, busy-lock (`Esc` + `Alt+Left`), secret clearing,
/// specific `password_in_use` error without leaking into `last_action_error`, happy path (with kit
/// still valid!), partial `old_daily_key_kept` banner + `RemoveKey` cleanup, and screenshots.
fn add_rejected_destination(
    daemon: &common::m3::M3Daemon,
    bin: &Path,
    work: &Path,
) -> kestic_core::model::Destination {
    let repo_rej = work.join("repo-rej");
    let (dest_rej, _) = add_local_destination(&daemon.client, bin, &repo_rej, "Wrong-Pw", |_| {});
    let src_rej = work.join("src-rej");
    fs::create_dir_all(&src_rej).expect("src");
    fs::write(src_rej.join("a.txt"), "hello").expect("file");
    let b_rej =
        Backup::new("RejDocs", Source::folder(&src_rej), dest_rej.id.clone()).expect("backup");
    let b_rej_id = daemon.client.add_backup(&b_rej).expect("add backup");
    isolated_secret_store()
        .set_secret(
            dest_rej.id.as_str(),
            SECRET_KIND_REPO,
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
    dest_rej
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
            let daemon = spawn_m3_daemon(root, M3DaemonOpts::on_request("gui", bus, &wrapper));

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
            let daemon = spawn_m3_daemon(root, M3DaemonOpts::on_request("gui", bus2, &wrapper));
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
            drop(daemon);

            // Run 3: `blocking_kind === "restic_unavailable"` with 0 backups still shows visible reason.
            verify_blocked_restic_unavailable_reason(root, &variant.bin, &smoke);
        },
    );
}
