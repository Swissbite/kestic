// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S01a offscreen GUI smoke tests (`AC-M6-01-1`, `AC-M6-01-2`, `AC-M6-01-3`, `AC-M6-01-5`,
//! `AC-M6-01-6`, `AC-M6-01-8`, `AC-M6-01-9`, `AC-M6-47-1 (c)`) in English and German.

use crate::common;

use common::m3::{M3Rig, StdFakes, latest_variant};
use common::release::serve;
use common::{SYSTEM_PROGRAMS_DIR, run_isolated_test, run_isolated_test_with_system_programs};
use kestic_core::model::{Destination, DestinationKind, KeepCount, Schedule, TimeOfDay};
use kestic_core::restic::install::{app_managed_binary, kestic_data_dir};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::config::load_config;
use kestic_test_support::gui::{
    DARK_ICON_THEME_ENV, assert_smoke_png, remove_smoke_png, set_dark_theme,
};
use kestic_test_support::password::strong_password;
use kestic_test_support::release_mock::{ReleaseFiles, TestSigningKey};
use kestic_test_support::tools::write_executable;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use time::macros::datetime;

fn smoke(root: &Path, scene: &str, (layout, lang): (&str, &str), env: &[(&str, &str)]) {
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
    let rig = M3Rig::start_on(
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
    if dark {
        env.push(DARK_ICON_THEME_ENV);
        remove_smoke_png("target/smoke-artifacts/m6-kit-s01-onboarding-dark-wide-en-step5.png");
    }
    smoke_shot(
        &sub_root,
        "m6-kit-s01-onboarding",
        shot,
        (layout, lang),
        &env,
    );
    set_dark_theme(&xdg_cfg, false);
    if dark {
        assert_smoke_png(
            "target/smoke-artifacts/m6-kit-s01-onboarding-dark-wide-en-step5.png",
            (1180, 740),
        );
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
            for (idx, (layout, lang, dark)) in [
                ("wide", "en", false),
                ("narrow", "de", false),
                ("wide", "en", true),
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
            let rig = M3Rig::start_on(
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

            smoke(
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
                write_executable(
                    &old_restic,
                    "#!/bin/sh\nif [ \"$1\" = \"version\" ]; then echo '{\"message_type\":\"version\",\"version\":\"0.16.4\"}'; exit 0; fi\nexit 1\n",
                );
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
                let rig = M3Rig::start_on(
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
                smoke(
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
            let rig = M3Rig::start_on(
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
            smoke(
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
                let rig = M3Rig::start_on(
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
                smoke(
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
            let rig = M3Rig::start_on(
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
            smoke(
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
            let rig = M3Rig::start_on(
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
            smoke(
                root,
                "m6-kit-s01-source-other-repo",
                ("wide", "en"),
                &[("HOME", &home_str), ("XDG_CONFIG_HOME", &cfg_str)],
            );
            rig.daemon.stop();
        },
    );
}

#[derive(Default)]
struct WizPortalState {
    calls: usize,
    first_directory: Option<bool>,
    first_multiple: Option<bool>,
    first_current_folder: Option<Vec<u8>>,
}

struct FakeWizPortalChooser {
    state: std::sync::Arc<std::sync::Mutex<WizPortalState>>,
    req_path: zbus::OwnedObjectPath,
}

#[zbus::interface(name = "org.freedesktop.portal.FileChooser")]
impl FakeWizPortalChooser {
    async fn open_file(
        &self,
        #[zbus(connection)] conn: &zbus::Connection,
        _parent_window: &str,
        _title: &str,
        options: std::collections::HashMap<String, zbus::OwnedVariant>,
    ) -> zbus::OwnedObjectPath {
        let call_index = {
            let mut st = self.state.lock().expect("lock portal state");
            st.calls += 1;
            if st.calls == 1 {
                st.first_directory = options
                    .get("directory")
                    .and_then(|v| bool::try_from(v).ok());
                st.first_multiple = options.get("multiple").and_then(|v| bool::try_from(v).ok());
                st.first_current_folder = options
                    .get("current_folder")
                    .and_then(|v| Vec::<u8>::try_from(v.clone()).ok());
            }
            st.calls
        };
        let conn = conn.clone();
        let req_path = self.req_path.clone();
        std::thread::spawn(move || {
            zbus::block_on(async move {
                let emitter = zbus::object_server::SignalEmitter::new(&conn, req_path.as_str())
                    .expect("emitter");
                let mut results: std::collections::HashMap<String, zbus::Variant<'_>> =
                    std::collections::HashMap::new();
                let code = match call_index {
                    1 => {
                        results.insert(
                            "uris".to_string(),
                            zbus::Variant::from(vec![
                                "file:///tmp/wiz-portal-a".to_string(),
                                "file:///tmp/wiz-portal-b".to_string(),
                            ]),
                        );
                        0
                    }
                    2 => 1,
                    _ => 2,
                };
                FakeWizPortalRequest::response(&emitter, code, results)
                    .await
                    .expect("emit Response");
            });
        });
        self.req_path.clone()
    }
}

struct FakeWizPortalRequest;

#[zbus::interface(name = "org.freedesktop.portal.Request")]
impl FakeWizPortalRequest {
    #[zbus(signal)]
    async fn response(
        emitter: &zbus::object_server::SignalEmitter<'_>,
        response: u32,
        results: std::collections::HashMap<String, zbus::Variant<'_>>,
    ) -> zbus::Result<()>;

    fn close(&self) {}
}

/// Issue #549: `NewBackupWizard` portal multi-select (`response == 0`), cancel-without-fallback
/// (`response == 1`), and error fallback (`response == 2`) through `wizExcludeAddFolderButton`
/// and `wizExcludeFolderChooserAnswer`.
#[test]
fn issue_549_wizard_portal_excludes_gui_smoke() {
    run_isolated_test(
        "issue_549_wizard_portal_excludes_gui_smoke",
        "KESTIC_M6_S01_WIZ_PORTAL_INNER",
        |root| {
            let home = root.join("home");
            let xdg_cfg = root.join("xdg-config");
            let repo = root.join("repo");
            fs::create_dir_all(home.join("Downloads")).expect("Downloads");
            fs::create_dir_all(&xdg_cfg).expect("xdg_cfg");
            fs::create_dir_all(&repo).expect("repo");
            fs::write(
                xdg_cfg.join("user-dirs.dirs"),
                "XDG_DOWNLOAD_DIR=\"$HOME/Downloads\"\n",
            )
            .expect("user-dirs.dirs");

            let _fakes = StdFakes::start();
            let portal_state =
                std::sync::Arc::new(std::sync::Mutex::new(WizPortalState::default()));
            let req_path =
                zbus::OwnedObjectPath::try_from("/org/freedesktop/portal/desktop/request/kestic/1")
                    .expect("req path");
            let chooser = FakeWizPortalChooser {
                state: std::sync::Arc::clone(&portal_state),
                req_path: req_path.clone(),
            };
            let _portal_conn = zbus::block_on(async move {
                let conn = zbus::Connection::session().await.expect("session");
                conn.object_server()
                    .at("/org/freedesktop/portal/desktop", chooser)
                    .await
                    .expect("serve chooser");
                conn.object_server()
                    .at(req_path, FakeWizPortalRequest)
                    .await
                    .expect("serve request");
                conn.request_name("org.freedesktop.portal.Desktop")
                    .await
                    .expect("request portal name");
                conn
            });

            let rig = M3Rig::start_on(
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
            kestic_test_support::gui::SmokeContext {
                kestic_bin: &common::find_kestic_binary(),
                iso: &iso,
                dbus_addr: &dbus_addr,
            }
            .run_ephemeral_with_env(
                "m6-kit-s01-ux-refinements",
                "wide",
                "en",
                &[],
                &[
                    ("HOME", &home_str),
                    ("XDG_CONFIG_HOME", &cfg_str),
                    ("KESTIC_SMOKE_DEST_NAME", "Wizard Portal Vault"),
                    ("KESTIC_SMOKE_FOLDER", &repo_str),
                    ("KESTIC_SMOKE_NEW_PASSWORD", &pw),
                    ("KESTIC_SMOKE_WIZ_PORTAL", "1"),
                ],
            );

            rig.daemon.stop();

            let st = portal_state.lock().expect("lock portal state");
            assert_eq!(
                st.calls, 3,
                "expected 3 portal calls (select, cancel, error)"
            );
            assert_eq!(st.first_directory, Some(true), "directory=true");
            assert_eq!(st.first_multiple, Some(true), "multiple=true");
            let mut expected_folder = home_str.as_bytes().to_vec();
            expected_folder.push(0);
            assert_eq!(
                st.first_current_folder.as_deref(),
                Some(expected_folder.as_slice()),
                "current_folder set to wizard sourcePath ($HOME)"
            );
        },
    );
}
