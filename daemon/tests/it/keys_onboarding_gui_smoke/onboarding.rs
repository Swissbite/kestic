// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! First-run onboarding wizard and recovery-kit activation/export GUI smoke tests.

use crate::common;
use common::daemon_rig::DaemonRig;
use common::fakes::{FakeUDisks2Filesystem, FakeUDisks2Handle, StdFakes};
use common::fixtures::serve;
use common::isolation::latest_variant;
use common::{SYSTEM_PROGRAMS_DIR, run_isolated_test, run_isolated_test_with_system_programs};
use kestic_core::model::{Destination, DestinationKind, KeepCount, Schedule, TimeOfDay};
use kestic_core::restic::install::{app_managed_binary, kestic_data_dir};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::config::load_config;
use kestic_test_support::delayed_daemon::DelayedDaemon;
use kestic_test_support::gui::{
    DARK_ICON_THEME_ENV, assert_smoke_png, remove_smoke_png, set_dark_theme,
};
use kestic_test_support::password::strong_password;
use kestic_test_support::release_mock::{ReleaseFiles, TestSigningKey};
use kestic_test_support::repo_template::copy_template_repo;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use time::macros::datetime;

fn s01_smoke(root: &Path, scene: &str, (layout, lang): (&str, &str), env: &[(&str, &str)]) {
    smoke_shot(root, scene, scene, (layout, lang), env);
}

fn smoke_shot(
    root: &Path,
    scene: &str,
    shot: &str,
    (layout, lang): (&str, &str),
    env: &[(&str, &str)],
) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_with_env(
        scene,
        layout,
        lang,
        &format!("target/smoke-artifacts/{shot}-{layout}-{lang}.png"),
        &[],
        env,
    );
}

fn run_onboarding_smoke_case(root: &Path, idx: usize, layout: &str, lang: &str, dark: bool) {
    let sub = format!("s01-{idx}");
    let sub_root = root.join(&sub);
    let home = sub_root.join("home");
    let xdg_cfg = sub_root.join("xdg-config");
    let bin_dir = sub_root.join("bin");
    let repo = sub_root.join("repo");
    fs::create_dir_all(&home).expect("home");
    fs::create_dir_all(&xdg_cfg).expect("xdg_cfg");
    fs::create_dir_all(&bin_dir).expect("bin_dir");
    fs::create_dir_all(&repo).expect("repo");
    fs::write(home.join("doc.txt"), vec![b'k'; 2048]).expect("seed home file");
    fs::write(
        xdg_cfg.join("user-dirs.dirs"),
        "XDG_DOWNLOAD_DIR=\"$HOME/Downloads\"\n",
    )
    .expect("user-dirs.dirs");

    // Fake ssh in PATH, no rclone -> ready types sort before rclone (AC-M6-01-3).
    let ssh = bin_dir.join("ssh");
    fs::write(&ssh, "#!/bin/sh\nexit 0\n").expect("fake ssh");
    let mut perms = fs::metadata(&ssh).expect("meta").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(&ssh, perms).expect("chmod ssh");

    let _fakes = StdFakes::start();
    let rig = DaemonRig::start_on(
        &sub_root,
        &latest_variant(),
        "",
        KESTIC_BUS_NAME,
        datetime!(2026-12-05 10:00:00 UTC),
        |o| {
            o.enable_scheduler = false;
            o.program_search_path = Some(bin_dir.as_os_str().to_os_string());
        },
    );

    let pw = strong_password();
    let repo_str = repo.to_string_lossy().into_owned();
    let home_str = home.to_string_lossy().into_owned();
    let cfg_str = xdg_cfg.to_string_lossy().into_owned();

    set_dark_theme(&xdg_cfg, dark);
    let shot = if dark {
        "m6-kit-s01-onboarding-dark"
    } else {
        "m6-kit-s01-onboarding"
    };
    let mut env = vec![
        ("HOME", home_str.as_str()),
        ("XDG_CONFIG_HOME", cfg_str.as_str()),
        ("KESTIC_SMOKE_DEST_NAME", "Local Vault"),
        ("KESTIC_SMOKE_FOLDER", repo_str.as_str()),
        ("KESTIC_SMOKE_NEW_PASSWORD", pw.as_str()),
    ];
    let step5_shot = format!("target/smoke-artifacts/{shot}-{layout}-{lang}-step5.png");
    if dark {
        env.push(DARK_ICON_THEME_ENV);
        remove_smoke_png(&step5_shot);
    }
    smoke_shot(
        &sub_root,
        "m6-kit-s01-onboarding",
        shot,
        (layout, lang),
        &env,
    );
    set_dark_theme(&xdg_cfg, false);
    if layout == "wide" {
        assert_smoke_png(&step5_shot, (1180, 740));
    }

    let cfg = load_config(&rig.daemon.config_path).expect("config saved");
    assert_eq!(
        cfg.destinations.len(),
        1,
        "AC-M6-01-9(a): destination saved"
    );
    assert!(
        cfg.destinations[0].has_recovery_kit(),
        "AC-M6-01-9(a): recovery kit active"
    );
    assert_eq!(cfg.backups.len(), 1, "AC-M6-01-9(a): backup saved");
    let b = &cfg.backups[0];
    assert_eq!(b.source.path, home, "AC-M6-01-2(a): source is $HOME");
    assert_eq!(
        b.schedule,
        Schedule::Daily {
            time: TimeOfDay::NOON,
        },
        "AC-M6-01-2(b): schedule daily 12:00"
    );
    assert_eq!(
        b.retention.keep_daily,
        Some(KeepCount::Count(7)),
        "AC-M6-01-2(c): 7 daily"
    );
    assert_eq!(
        b.retention.keep_weekly,
        Some(KeepCount::Count(4)),
        "AC-M6-01-2(c): 4 weekly"
    );
    assert_eq!(
        b.retention.keep_monthly,
        Some(KeepCount::Count(12)),
        "AC-M6-01-2(c): 12 monthly"
    );
    assert!(
        b.excludes.folders.contains(&"$HOME/.cache".to_string()),
        "AC-M6-01-2(d): $HOME/.cache excluded"
    );
    assert!(
        b.excludes.folders.contains(&"$HOME/Downloads".to_string()),
        "AC-M6-01-2(d): $HOME/Downloads excluded"
    );
    assert!(b.excludes.exclude_trash, "AC-M6-01-2(d): exclude_trash set");
    assert!(
        b.excludes.exclude_caches,
        "AC-M6-01-2(d): exclude_caches set"
    );
    assert!(
        b.excludes.one_file_system,
        "AC-M6-01-2(e) / AC-M6-47-1(c): one_file_system set"
    );

    let state = rig.daemon.client.get_state().expect("get_state");
    assert!(
        state.recent_runs.is_empty(),
        "AC-M6-01-9(b): no run started"
    );
    assert_eq!(
        state.backups[0].next_scheduled_at_unix,
        Some(datetime!(2026-12-05 11:00:00 UTC).unix_timestamp()),
        "AC-M6-01-9(c): next run scheduled for 12:00 Europe/Zurich"
    );

    rig.daemon.stop();
}

/// AC-M6-01-1, AC-M6-01-2, AC-M6-01-3, AC-M6-01-5, AC-M6-01-6, AC-M6-01-9, AC-M6-47-1 (c):
/// Full 5-step onboarding offscreen in English (wide) and German (narrow), with per-step
/// screenshots and verification of the saved config, recovery kit, and zero started runs.
#[test]
fn m6_s01_onboarding_gui_smoke() {
    run_isolated_test(
        "m6_s01_onboarding_gui_smoke",
        "KESTIC_M6_S01_SMOKE_INNER",
        |root| {
            // AC-M9-217-2 (b): renders wide EN + DE light & dark step5 screenshots (`1180x740`).
            for (idx, (layout, lang, dark)) in [
                ("wide", "en", false),
                ("wide", "de", false),
                ("narrow", "de", false),
                ("wide", "en", true),
                ("wide", "de", true),
            ]
            .iter()
            .enumerate()
            {
                run_onboarding_smoke_case(root, idx, layout, lang, *dark);
            }
        },
    );
}

/// AC-M6-01-8 (a): cancelling the onboarding wizard at Step 4 in the GUI leaves no repository,
/// no recovery key, and no saved destinations/backups.
#[test]
fn m6_s01_onboarding_cancel_gui_smoke() {
    run_isolated_test(
        "m6_s01_onboarding_cancel_gui_smoke",
        "KESTIC_M6_S01_CANCEL_INNER",
        |root| {
            let home = root.join("home");
            let xdg_cfg = root.join("xdg-config");
            let repo = root.join("repo");
            fs::create_dir_all(&home).expect("home");
            fs::create_dir_all(&xdg_cfg).expect("xdg_cfg");
            fs::create_dir_all(&repo).expect("repo");

            let _fakes = StdFakes::start();
            let rig = DaemonRig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-05 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let cfg_before = fs::read_to_string(&rig.daemon.config_path).ok();

            let pw = strong_password();
            let repo_str = repo.to_string_lossy().into_owned();
            let home_str = home.to_string_lossy().into_owned();
            let cfg_str = xdg_cfg.to_string_lossy().into_owned();

            s01_smoke(
                root,
                "m6-kit-s01-cancel",
                ("wide", "en"),
                &[
                    ("HOME", &home_str),
                    ("XDG_CONFIG_HOME", &cfg_str),
                    ("KESTIC_SMOKE_DEST_NAME", "Cancelled Vault"),
                    ("KESTIC_SMOKE_FOLDER", &repo_str),
                    ("KESTIC_SMOKE_NEW_PASSWORD", &pw),
                ],
            );

            assert!(
                !repo.join("config").exists(),
                "AC-M6-01-8(a): no repository initialized after cancel"
            );
            assert_eq!(
                fs::read_to_string(&rig.daemon.config_path).ok(),
                cfg_before,
                "AC-M6-01-8(a): config.toml unchanged after cancel"
            );
            let state = rig.daemon.client.get_state().expect("get_state");
            assert!(
                state.destinations.is_empty(),
                "AC-M6-01-8(a): no destinations"
            );
            assert!(state.backups.is_empty(), "AC-M6-01-8(a): no backups");

            rig.daemon.stop();
        },
    );
}

/// AC-M6-01-10, AC-M6-01-11, AC-M6-01-15: outdated (0.16.4) and missing restic in Welcome and
/// Onboarding, non-blocking wizard steps, visible disabled reasons, and in-place download.
#[test]
fn ac_m6_01_10_11_15_outdated_and_missing_restic_gui_smoke() {
    run_isolated_test_with_system_programs(
        "ac_m6_01_10_11_15_outdated_and_missing_restic_gui_smoke",
        "KESTIC_M6_S01_RESTIC_SMOKE_INNER",
        |root| {
            let sys_bin = root.join(SYSTEM_PROGRAMS_DIR);
            fs::create_dir_all(&sys_bin).expect("sys_bin");
            let old_restic = sys_bin.join("restic");

            // (1) Outdated restic 0.16.4 (narrow/de before download, wide/en with in-place download)
            for (idx, (layout, lang, do_dl)) in [("narrow", "de", false), ("wide", "en", true)]
                .iter()
                .enumerate()
            {
                kestic_test_support::release_mock::write_restic_0_16_4_stand_in(&old_restic);
                let sub_root = root.join(format!("outdated-{idx}"));
                let home = sub_root.join("home");
                let xdg_cfg = sub_root.join("xdg-config");
                let repo = sub_root.join("repo");
                fs::create_dir_all(&home).expect("home");
                fs::create_dir_all(&xdg_cfg).expect("xdg_cfg");
                fs::create_dir_all(&repo).expect("repo");

                let key = TestSigningKey::generate("kestic-test-release");
                let files = ReleaseFiles::signed("0.99.0", &key);
                let _mock = serve(&files, &key, Vec::new());

                let _fakes = StdFakes::start();
                let rig = DaemonRig::start_on(
                    &sub_root,
                    &latest_variant(),
                    "",
                    KESTIC_BUS_NAME,
                    datetime!(2026-12-05 10:00:00 UTC),
                    |o| {
                        o.enable_scheduler = false;
                        o.set_restic_provider = false;
                    },
                );

                let repo_str = repo.to_string_lossy().into_owned();
                let home_str = home.to_string_lossy().into_owned();
                let cfg_str = xdg_cfg.to_string_lossy().into_owned();
                let dl_flag = if *do_dl { "1" } else { "0" };
                s01_smoke(
                    &sub_root,
                    "m6-kit-s01-restic-outdated",
                    (layout, lang),
                    &[
                        ("HOME", &home_str),
                        ("XDG_CONFIG_HOME", &cfg_str),
                        ("TZ", "Europe/Zurich"),
                        ("KESTIC_SMOKE_FOLDER", &repo_str),
                        ("KESTIC_SMOKE_RESTIC_DOWNLOAD", dl_flag),
                    ],
                );
                rig.daemon.stop();
            }

            // (2) Missing restic (remove stand-in and any app-managed restic) -> AC-M6-01-15 + AC-M6-01-10
            let _ = fs::remove_file(&old_restic);
            if let Some(data_dir) = kestic_data_dir(
                std::env::var_os("HOME").as_deref(),
                std::env::var_os("XDG_DATA_HOME").as_deref(),
            ) {
                let _ = fs::remove_file(app_managed_binary(&data_dir));
            }
            let miss_root = root.join("missing");
            let home = miss_root.join("home");
            let xdg_cfg = miss_root.join("xdg-config");
            let repo = miss_root.join("repo");
            let empty_bin = miss_root.join("empty-bin");
            fs::create_dir_all(&home).expect("home");
            fs::create_dir_all(&xdg_cfg).expect("xdg_cfg");
            fs::create_dir_all(&repo).expect("repo");
            fs::create_dir_all(&empty_bin).expect("empty_bin");

            let _fakes = StdFakes::start();
            let rig = DaemonRig::start_on(
                &miss_root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-05 10:00:00 UTC),
                |o| {
                    o.enable_scheduler = false;
                    o.set_restic_provider = false;
                    o.program_search_path = Some(empty_bin.as_os_str().to_os_string());
                },
            );
            let repo_str = repo.to_string_lossy().into_owned();
            let home_str = home.to_string_lossy().into_owned();
            let cfg_str = xdg_cfg.to_string_lossy().into_owned();
            s01_smoke(
                &miss_root,
                "m6-kit-s01-restic-outdated",
                ("wide", "en"),
                &[
                    ("HOME", &home_str),
                    ("XDG_CONFIG_HOME", &cfg_str),
                    ("KESTIC_SMOKE_FOLDER", &repo_str),
                    ("KESTIC_SMOKE_RESTIC_MISSING", "1"),
                ],
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M6-01-12, AC-M6-01-13 (c), AC-M6-01-14, AC-M6-01-16, AC-M6-01-17:
/// UX refinements in onboarding (auto-test on Next, prefilled name, step names, password warning,
/// simple summary excludes, expert mode raw text, other-repo warning, closing running screen).
#[test]
fn ac_m6_01_12_13_14_16_17_ux_refinements_gui_smoke() {
    run_isolated_test(
        "ac_m6_01_12_13_14_16_17_ux_refinements_gui_smoke",
        "KESTIC_M6_S01_UX_SMOKE_INNER",
        |root| {
            for (idx, (layout, lang, expert)) in [("wide", "en", false), ("narrow", "de", true)]
                .iter()
                .enumerate()
            {
                let sub_root = root.join(format!("ux-{idx}"));
                let home = sub_root.join("home");
                let xdg_cfg = sub_root.join("xdg-config");
                let other_repo = home.join("other-kestic-repo");
                let repo = sub_root.join("MyVault");
                fs::create_dir_all(&home).expect("home");
                fs::create_dir_all(&xdg_cfg).expect("xdg_cfg");
                fs::create_dir_all(&other_repo).expect("other_repo");
                fs::create_dir_all(&repo).expect("repo");
                fs::write(home.join("doc.txt"), vec![b'k'; 2048]).expect("seed file");
                fs::write(
                    xdg_cfg.join("user-dirs.dirs"),
                    "XDG_DOWNLOAD_DIR=\"$HOME/Downloads\"\n",
                )
                .expect("user-dirs.dirs");

                let _fakes = StdFakes::start();
                let rig = DaemonRig::start_on(
                    &sub_root,
                    &latest_variant(),
                    "",
                    KESTIC_BUS_NAME,
                    datetime!(2026-12-05 10:00:00 UTC),
                    |o| o.enable_scheduler = false,
                );
                if *expert {
                    rig.daemon
                        .client
                        .set_expert_mode(true)
                        .expect("enable expert_mode");
                }

                let pw = strong_password();
                let repo_str = repo.to_string_lossy().into_owned();
                let home_str = home.to_string_lossy().into_owned();
                let cfg_str = xdg_cfg.to_string_lossy().into_owned();
                s01_smoke(
                    &sub_root,
                    "m6-kit-s01-ux-refinements",
                    (layout, lang),
                    &[
                        ("HOME", &home_str),
                        ("XDG_CONFIG_HOME", &cfg_str),
                        ("TZ", "Europe/Zurich"),
                        ("KESTIC_SMOKE_FOLDER", &repo_str),
                        ("KESTIC_SMOKE_NEW_PASSWORD", &pw),
                        ("KESTIC_SMOKE_OTHER_REPO", "0"),
                        ("KESTIC_SMOKE_EXPERT", if *expert { "1" } else { "0" }),
                    ],
                );
                rig.daemon.stop();
            }

            // AC-M6-01-12 (d): Connect Existing Backup on an empty folder disables Next.
            let conn_root = root.join("connect-missing");
            let home = conn_root.join("home");
            let xdg_cfg = conn_root.join("xdg-config");
            let empty_dir = conn_root.join("empty-repo");
            fs::create_dir_all(&home).expect("home");
            fs::create_dir_all(&xdg_cfg).expect("xdg_cfg");
            fs::create_dir_all(&empty_dir).expect("empty_dir");

            let _fakes = StdFakes::start();
            let rig = DaemonRig::start_on(
                &conn_root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-05 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let empty_str = empty_dir.to_string_lossy().into_owned();
            let home_str = home.to_string_lossy().into_owned();
            let cfg_str = xdg_cfg.to_string_lossy().into_owned();
            s01_smoke(
                &conn_root,
                "m6-kit-s01-connect-missing",
                ("wide", "en"),
                &[
                    ("HOME", &home_str),
                    ("XDG_CONFIG_HOME", &cfg_str),
                    ("KESTIC_SMOKE_FOLDER", &empty_str),
                    ("KESTIC_SMOKE_NEW_PASSWORD", &strong_password()),
                ],
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M6-01-16: source step automatically excludes own local destination and warns with one-click
/// exclude for another Kestic destination inside the source.
#[test]
fn ac_m6_01_16_source_step_excludes_own_and_warns_other_repo_gui_smoke() {
    run_isolated_test(
        "ac_m6_01_16_source_step_excludes_own_and_warns_other_repo_gui_smoke",
        "KESTIC_M6_S01_16_SMOKE_INNER",
        |root| {
            let home = root.join("home");
            let xdg_cfg = root.join("xdg-config");
            let own_repo = home.join("own-kestic-repo");
            let other_repo = home.join("other-kestic-repo");
            fs::create_dir_all(&home).expect("home");
            fs::create_dir_all(&xdg_cfg).expect("xdg_cfg");
            fs::create_dir_all(&own_repo).expect("own_repo");
            fs::create_dir_all(&other_repo).expect("other_repo");

            let _fakes = StdFakes::start();
            let rig = DaemonRig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-05 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let own_dest = Destination::new("OwnRepo", DestinationKind::Local { path: own_repo })
                .expect("own dest");
            rig.daemon
                .client
                .add_destination(&own_dest, "init", &strong_password(), &Default::default())
                .expect("add own dest");

            let other_dest =
                Destination::new("OtherRepo", DestinationKind::Local { path: other_repo })
                    .expect("other dest");
            rig.daemon
                .client
                .add_destination(&other_dest, "init", &strong_password(), &Default::default())
                .expect("add other dest");

            let home_str = home.to_string_lossy().into_owned();
            let cfg_str = xdg_cfg.to_string_lossy().into_owned();
            s01_smoke(
                root,
                "m6-kit-s01-source-other-repo",
                ("wide", "en"),
                &[("HOME", &home_str), ("XDG_CONFIG_HOME", &cfg_str)],
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M6-01-14 (b), AC-M8-549-4: `NewBackupWizard` native multi-folder picker
/// (`ExcludeFolderPickerDialog`) opened from `wizExcludeAddFolderButton` navigates into a
/// subfolder via keyboard, selects it with `Space`, and adds it to the wizard exclude list.
#[test]
fn issue_549_wizard_exclude_picker_gui_smoke() {
    run_isolated_test(
        "issue_549_wizard_exclude_picker_gui_smoke",
        "KESTIC_M6_S01_WIZ_PICKER_INNER",
        |root| {
            let home = root.join("home");
            let xdg_cfg = root.join("xdg-config");
            let repo = root.join("repo");
            fs::create_dir_all(home.join("Downloads")).expect("Downloads");
            fs::create_dir_all(home.join("Projects/sub1")).expect("Projects/sub1");
            fs::create_dir_all(&xdg_cfg).expect("xdg_cfg");
            fs::create_dir_all(&repo).expect("repo");
            fs::write(
                xdg_cfg.join("user-dirs.dirs"),
                "XDG_DOWNLOAD_DIR=\"$HOME/Downloads\"\n",
            )
            .expect("user-dirs.dirs");

            let _fakes = StdFakes::start();
            let rig = DaemonRig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-05 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let home_str = home.to_string_lossy().into_owned();
            let cfg_str = xdg_cfg.to_string_lossy().into_owned();
            let repo_str = repo.to_string_lossy().into_owned();
            let pw = strong_password();

            let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let ctx = kestic_test_support::gui::SmokeContext {
                kestic_bin: &common::find_kestic_binary(),
                iso: &iso,
                dbus_addr: &dbus_addr,
            };
            for (layout, lang) in [("wide", "en"), ("narrow", "de")] {
                ctx.run_ephemeral_with_env(
                    "m6-kit-s01-ux-refinements",
                    layout,
                    lang,
                    &[],
                    &[
                        ("HOME", &home_str),
                        ("XDG_CONFIG_HOME", &cfg_str),
                        ("KESTIC_SMOKE_DEST_NAME", "Wizard Picker Vault"),
                        ("KESTIC_SMOKE_FOLDER", &repo_str),
                        ("KESTIC_SMOKE_NEW_PASSWORD", &pw),
                        ("KESTIC_SMOKE_WIZ_PICKER", "1"),
                    ],
                );
            }

            rig.daemon.stop();
        },
    );
}

const HOLD_CAP: Duration = Duration::from_secs(30);

fn start_gated_kit_daemon(
    dbus_addr: &str,
    back: &str,
    hold_file: std::path::PathBuf,
) -> DelayedDaemon {
    DelayedDaemon::start_gated(dbus_addr, KESTIC_BUS_NAME, back, move |member, _| {
        if matches!(
            member,
            "AddDestination" | "ConnectDestination" | "ActivateRecoveryKit"
        ) {
            DelayedDaemon::hold_until_removed(&hold_file, HOLD_CAP);
        }
    })
}

fn s02b_smoke(root: &Path, scene: &str, (layout, lang): (&str, &str), env: &[(&str, &str)]) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_with_env(
        scene,
        layout,
        lang,
        &format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png"),
        &[],
        env,
    );
}

/// The passphrase in the kit file `text`, from its line in English or German.
fn kit_passphrase(text: &str) -> &str {
    text.lines()
        .find_map(|line| {
            line.strip_prefix("Recovery passphrase: ")
                .or_else(|| line.strip_prefix("Recovery-Passphrase: "))
        })
        .expect("the kit names the passphrase")
}

/// restic `args` on `repo` with `password` (from a 0600 file that is removed afterwards).
fn restic_with(
    restic: &Path,
    repo: &Path,
    password: &str,
    dir: &Path,
    args: &[&str],
) -> std::process::Output {
    let file = dir.join("kit.pw");
    fs::write(&file, password).expect("password file");
    fs::set_permissions(&file, fs::Permissions::from_mode(0o600)).expect("mode");
    let output = Command::new(restic)
        .arg("-r")
        .arg(repo)
        .arg("--password-file")
        .arg(&file)
        .args(args)
        .env("RESTIC_CACHE_DIR", dir.join("cache"))
        .output()
        .expect("run restic");
    fs::remove_file(&file).expect("remove password file");
    output
}

/// Whether restic opens `repo` with `password` (`snapshots`).
fn opens(restic: &Path, repo: &Path, password: &str, dir: &Path) -> bool {
    restic_with(restic, repo, password, dir, &["snapshots", "--json"])
        .status
        .success()
}

fn set_mode(path: &Path, mode: u32) {
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("change mode");
}

/// AC-M6-02-8 (a) to (c): after «Add Destination» with the kit step, the kit page of the
/// destination (a) shows the key ID and the creation day, (b) holds the passphrase in no
/// property, and (c) offers «Renew Kit…». The kit saved in the wizard is the activated one: its
/// passphrase opens the repository, and the page names the recorded key.
#[test]
fn ac_m6_02_8_kit_page_shows_id_and_date_only() {
    run_isolated_test(
        "ac_m6_02_8_kit_page_shows_id_and_date_only",
        "KESTIC_M6_02B_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let back = format!("{KESTIC_BUS_NAME}.Real");
            let rig = DaemonRig::start_on(
                root,
                &latest_variant(),
                "",
                &back,
                datetime!(2026-12-01 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let work = root.join("kit-work");
            fs::create_dir_all(&work).expect("work folder");
            let hold_file = work.join("hold-gate");
            let hold_str = hold_file.to_string_lossy().into_owned();
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let _stand_in = start_gated_kit_daemon(&dbus_addr, &back, hold_file);
            for (index, layout_lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ]
            .into_iter()
            .enumerate()
            {
                let name = format!("Disk {index}");
                let repo = work.join(format!("repo-{index}"));
                fs::create_dir_all(&repo).expect("repository folder");
                let kit_file = work.join(format!("kit-{index}.txt"));
                let status_file = work.join(format!("status-{index}.txt"));
                let password = strong_password();
                s02b_smoke(
                    root,
                    "m6-kit-flow",
                    layout_lang,
                    &[
                        ("KESTIC_SMOKE_DEST_NAME", name.as_str()),
                        ("KESTIC_SMOKE_FOLDER", &repo.to_string_lossy()),
                        ("KESTIC_SMOKE_NEW_PASSWORD", password.as_str()),
                        ("KESTIC_SMOKE_KIT_FILE", &kit_file.to_string_lossy()),
                        ("KESTIC_SMOKE_STATUS_FILE", &status_file.to_string_lossy()),
                        ("KESTIC_SMOKE_HOLD_FILE", &hold_str),
                    ],
                );
                let mode = fs::metadata(&kit_file)
                    .expect("kit file")
                    .permissions()
                    .mode();
                assert_eq!(mode & 0o777, 0o600, "the kit file is private");
                let kit = fs::read_to_string(&kit_file).expect("read the kit file");
                assert!(
                    opens(&rig.variant.bin, &repo, kit_passphrase(&kit), &work),
                    "the saved kit opens the repository"
                );
                let config = load_config(&rig.daemon.config_path).expect("config");
                let dest = config
                    .destinations
                    .iter()
                    .find(|d| d.name == name)
                    .expect("the destination is saved");
                let key_id = dest
                    .recovery_kit_key()
                    .map(str::to_owned)
                    .expect("a kit is recorded");
                let shown = fs::read_to_string(&status_file).expect("status line");
                assert!(
                    shown.contains(&format!("{}…", &key_id[..8])),
                    "(a) the page names the recorded key: {shown}"
                );
                fs::remove_file(&kit_file).expect("remove the kit file");
            }
            rig.daemon.stop();
        },
    );
}

/// The kit cannot be added (read-only `keys`): «Add Destination» saves the destination, says
/// that the kit is not active and leaves only by «Close»; «Create Kit…» on the kit page of
/// another destination says the same. Neither destination records a kit.
#[test]
fn kit_not_active_is_reported_in_the_wizard_and_on_the_kit_page() {
    run_isolated_test(
        "kit_not_active_is_reported_in_the_wizard_and_on_the_kit_page",
        "KESTIC_M6_02B_GUI_FAIL_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let back = format!("{KESTIC_BUS_NAME}.Real");
            let rig = DaemonRig::start_on(
                root,
                &latest_variant(),
                "",
                &back,
                datetime!(2026-12-01 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let work = root.join("kit-work");
            fs::create_dir_all(&work).expect("work folder");
            let hold_file = work.join("hold-gate");
            let hold_str = hold_file.to_string_lossy().into_owned();
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let _stand_in = start_gated_kit_daemon(&dbus_addr, &back, hold_file);
            let nas = rig.add_destination("NAS", |_| {});
            let kestic_core::model::DestinationKind::Local { path: nas_repo } = &nas.kind else {
                panic!("a local destination");
            };
            set_mode(&nas_repo.join("keys"), 0o555);
            for (index, layout_lang) in [("wide", "en"), ("narrow", "de")].into_iter().enumerate() {
                let name = format!("Shared {index}");
                let repo =
                    copy_template_repo(&rig.variant.bin, &work.join(format!("repo-{index}")));
                set_mode(&repo.path.join("keys"), 0o555);
                s02b_smoke(
                    root,
                    "m6-kit-failure",
                    layout_lang,
                    &[
                        ("KESTIC_SMOKE_DEST_NAME", name.as_str()),
                        ("KESTIC_SMOKE_DEST_ID", nas.id.as_str()),
                        ("KESTIC_SMOKE_FOLDER", &repo.path.to_string_lossy()),
                        ("KESTIC_SMOKE_REPO_PASSWORD", repo.password.as_str()),
                        (
                            "KESTIC_SMOKE_KIT_FILE",
                            &work
                                .join(format!("cancelled-kit-{index}.txt"))
                                .to_string_lossy(),
                        ),
                        ("KESTIC_SMOKE_HOLD_FILE", &hold_str),
                    ],
                );
                let config = load_config(&rig.daemon.config_path).expect("config");
                let saved = config
                    .destinations
                    .iter()
                    .find(|d| d.name == name)
                    .expect("the destination is saved");
                assert_eq!(saved.recovery_kit_key(), None, "no kit recorded for {name}");
                set_mode(&repo.path.join("keys"), 0o755);
            }
            let config = load_config(&rig.daemon.config_path).expect("config");
            let nas_saved = config.destination(&nas.id).expect("NAS");
            assert_eq!(
                nas_saved.recovery_kit_key(),
                None,
                "no kit recorded for NAS"
            );
            set_mode(&nas_repo.join("keys"), 0o755);
            rig.daemon.stop();
        },
    );
}

/// AC-M6-02-1 (a), (b), AC-M6-02-3 (a) and AC-M6-03-5 (a)-(c) through «Set up first backup»:
/// the kit stage follows the password, saving inside the chosen source (the home folder) writes
/// the kit file with mode 0600 and shows a Warning banner while saving outside shows a Positive
/// banner, and after saving (a) the repository has two keys, (b) the configuration records the
/// recovery key, and the passphrase of the saved kit opens the repository.
fn run_onboarding_kit_smoke(root: &Path, layout_lang: (&str, &str)) {
    let _fakes = StdFakes::start();
    let back = format!("{KESTIC_BUS_NAME}.Real");
    let rig = DaemonRig::start_on(
        root,
        &latest_variant(),
        "",
        &back,
        datetime!(2026-12-01 10:00:00 UTC),
        |o| o.enable_scheduler = false,
    );
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    let _stand_in = start_gated_kit_daemon(&dbus_addr, &back, root.join("unused-hold-gate"));
    let work = root.join("kit-work");
    let repo = work.join("repo");
    // The default source of the wizard: the (isolated) home folder.
    let source = kestic_test_support::gui::IsolatedEnv::adopt(root).home;
    fs::create_dir_all(&repo).expect("repository folder");
    let kit_file = work.join("kit.txt");
    let password = strong_password();
    s02b_smoke(
        root,
        "m6-kit-onboarding",
        layout_lang,
        &[
            ("KESTIC_SMOKE_DEST_NAME", "Disk"),
            ("KESTIC_SMOKE_FOLDER", &repo.to_string_lossy()),
            ("KESTIC_SMOKE_SOURCE", &source.to_string_lossy()),
            ("KESTIC_SMOKE_NEW_PASSWORD", password.as_str()),
            ("KESTIC_SMOKE_KIT_FILE", &kit_file.to_string_lossy()),
        ],
    );
    let keys = restic_with(
        &rig.variant.bin,
        &repo,
        password.as_str(),
        &work,
        &["key", "list", "--json"],
    );
    let keys: Vec<serde_json::Value> = serde_json::from_slice(&keys.stdout).expect("key list");
    assert_eq!(keys.len(), 2, "(a) the password key and the recovery key");
    let config = load_config(&rig.daemon.config_path).expect("config");
    let dest = config
        .destinations
        .iter()
        .find(|d| d.name == "Disk")
        .expect("the destination is saved");
    let key_id = dest
        .recovery_kit_key()
        .map(str::to_owned)
        .expect("(b) a kit is recorded");
    assert!(
        keys.iter().any(|k| k["id"] == key_id.as_str()),
        "(b) the recorded key is in the repository"
    );
    assert!(
        config.backups.iter().any(|b| b.destination_id == dest.id),
        "the backup is saved on the destination"
    );
    let kit = fs::read_to_string(&kit_file).expect("read the kit file");
    assert!(
        opens(&rig.variant.bin, &repo, kit_passphrase(&kit), &work),
        "AC-M6-02-3 (a) the saved kit opens the repository"
    );
    let in_source = source.join("kit.txt");
    assert!(
        in_source.exists(),
        "AC-M6-03-5 (a) kit file is written inside the chosen source"
    );
    let in_source_mode = fs::metadata(&in_source)
        .expect("stat in-source kit file")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(
        in_source_mode, 0o600,
        "AC-M6-03-5 (a) / AC-M6-03-8 (a) in-source kit file has mode 0600"
    );
    let in_source_kit = fs::read_to_string(&in_source).expect("read in-source kit file");
    assert!(
        opens(
            &rig.variant.bin,
            &repo,
            kit_passphrase(&in_source_kit),
            &work
        ),
        "AC-M6-03-5 (a) the in-source kit file opens the repository"
    );
    rig.daemon.stop();
}

#[test]
fn ac_m6_02_1_first_backup_wizard_activates_the_kit() {
    run_isolated_test(
        "ac_m6_02_1_first_backup_wizard_activates_the_kit",
        "KESTIC_M6_02B_GUI_ONBOARDING_INNER",
        |root| run_onboarding_kit_smoke(root, ("narrow", "de")),
    );
}

/// AC-M6-03-5 (c): English wide onboarding smoke covering Warning (inside source), Error
/// (non-local URL and existing file) and Positive (outside source) banners on `RecoveryKitSheet`.
#[test]
fn ac_m6_03_5_kit_export_warning_in_english_wide_onboarding() {
    run_isolated_test(
        "ac_m6_03_5_kit_export_warning_in_english_wide_onboarding",
        "KESTIC_M6_03_5_GUI_ONBOARDING_EN_INNER",
        |root| run_onboarding_kit_smoke(root, ("wide", "en")),
    );
}

/// Issue #388: «Save to Removable Media…» in the onboarding kit step and on `RecoveryKitPage`
/// lists mounted removable drives from the UDisks2 fake (excluding internal drives), writes
/// `kestic-recovery-kit.txt` with mode 0600 and read-back verification, suggests unmounting, and
/// refuses to overwrite an existing file (wide EN and narrow DE).
#[test]
fn issue_388_save_kit_to_removable_media_in_onboarding_and_kit_page() {
    run_isolated_test(
        "issue_388_save_kit_to_removable_media_in_onboarding_and_kit_page",
        "KESTIC_ISSUE_388_KIT_MEDIA_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let udisks = FakeUDisks2Handle::start();
            let work = root.join("kit-media-work");
            let usb1 = work.join("usb-1");
            let usb2 = work.join("usb-2");
            let internal = work.join("internal-nvme");
            fs::create_dir_all(&usb1).expect("usb1");
            fs::create_dir_all(&usb2).expect("usb2");
            fs::create_dir_all(&internal).expect("internal");

            udisks.add_filesystem(FakeUDisks2Filesystem {
                device_name: "sdb1".to_string(),
                label: "USB-Kit-1".to_string(),
                uuid: "1111-1111".to_string(),
                mount_points: vec![usb1.to_string_lossy().into_owned()],
                drive_name: "usb_drive_1".to_string(),
                size_bytes: 16_000_000_000,
                removable: true,
                connection_bus: "usb".to_string(),
            });
            udisks.add_filesystem(FakeUDisks2Filesystem {
                device_name: "sdc1".to_string(),
                label: "USB-Kit-2".to_string(),
                uuid: "2222-2222".to_string(),
                mount_points: vec![usb2.to_string_lossy().into_owned()],
                drive_name: "usb_drive_2".to_string(),
                size_bytes: 32_000_000_000,
                removable: true,
                connection_bus: "usb".to_string(),
            });
            udisks.add_filesystem(FakeUDisks2Filesystem {
                device_name: "nvme0n1p1".to_string(),
                label: "Internal-NVMe".to_string(),
                uuid: "9999-9999".to_string(),
                mount_points: vec![internal.to_string_lossy().into_owned()],
                drive_name: "nvme_drive".to_string(),
                size_bytes: 512_000_000_000,
                removable: false,
                connection_bus: "nvme".to_string(),
            });

            let rig = DaemonRig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let nas = rig.add_destination("NAS", |_| {});
            let source = kestic_test_support::gui::IsolatedEnv::adopt(root).home;

            for (index, layout_lang) in [("wide", "en"), ("narrow", "de")].into_iter().enumerate() {
                let repo = work.join(format!("repo-{index}"));
                fs::create_dir_all(&repo).expect("repo");
                let password = strong_password();
                let kit1 = usb1.join("kestic-recovery-kit.txt");
                let kit2 = usb2.join("kestic-recovery-kit.txt");
                let _ = fs::remove_file(&kit1);
                let _ = fs::remove_file(&kit2);

                s02b_smoke(
                    root,
                    "m6-kit-removable-media",
                    layout_lang,
                    &[
                        ("KESTIC_SMOKE_DEST_ID", nas.id.as_str()),
                        ("KESTIC_SMOKE_DEST_NAME", &format!("Disk {index}")),
                        ("KESTIC_SMOKE_SOURCE", &source.to_string_lossy()),
                        ("KESTIC_SMOKE_FOLDER", &repo.to_string_lossy()),
                        ("KESTIC_SMOKE_NEW_PASSWORD", password.as_str()),
                    ],
                );

                for kit_path in [&kit1, &kit2] {
                    assert!(
                        kit_path.exists(),
                        "kit file written: {}",
                        kit_path.display()
                    );
                    let mode = fs::metadata(kit_path).expect("meta").permissions().mode() & 0o777;
                    assert_eq!(mode, 0o600, "kit file on removable media has mode 0600");
                    let text = fs::read_to_string(kit_path).expect("read kit file");
                    assert!(
                        !kit_passphrase(&text).is_empty(),
                        "kit file contains recovery passphrase"
                    );
                }
            }
            rig.daemon.stop();
        },
    );
}
