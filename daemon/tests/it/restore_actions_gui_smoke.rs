// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Consolidated offscreen GUI smoke suite for restore dialogs, overwrite confirmations,
//! outcome chips, path mapping, mount warnings, restore banners, snapshot delete preview,
//! and action-hiding on sub-pages.

use crate::common;
use common::VersionDependent;
use common::daemon_rig::{DaemonRig, GuiSmokeRig, start_gui_rig_with};
use common::fakes::{FakeSetup, StdFakes};
use common::fixtures::{
    RawSnapshot, add_local_destination, backup_dir, backup_stdin, set_daemon_language, small_tree,
    snapshot_username,
};
use common::isolation::{ResticVariant, latest_variant, restic_variants_all};
use common::state_wait::{backup_summary, wait_for_state};
use common::{find_kestic_binary, run_isolated_test};
use kestic_core::model::{
    Backup, Destination, DestinationKind, RunConditions, RunKind, RunStatus, Source,
};
use kestic_core::mount::{FakeMountInspector, FakeMountState};
use kestic_core::schedule::scheduler::TimezoneSpec;
use kestic_daemon::dbus_api::{BackendSecrets, KESTIC_BUS_NAME};
use kestic_test_support::gui::{
    DARK_ICON_THEME_ENV, IsolatedEnv, SmokeContext, assert_smoke_png, remove_smoke_png,
    set_dark_theme,
};
use kestic_test_support::repo_template::copy_template_repo;
use kestic_test_support::wait::try_poll_every;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io::ErrorKind;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use time::macros::datetime;

fn run_smoke(
    root: &Path,
    scenario: &str,
    layout: &str,
    lang: &str,
    screenshot_rel: &str,
    env: &[(&str, &str)],
) {
    let iso = IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    SmokeContext {
        kestic_bin: &find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_with_env(scenario, layout, lang, screenshot_rel, &[], env);
}

fn run_smoke_ephemeral(
    root: &Path,
    scenario: &str,
    layout: &str,
    lang: &str,
    env: &[(&str, &str)],
) {
    let iso = IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    SmokeContext {
        kestic_bin: &find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_ephemeral_with_env(scenario, layout, lang, &[], env);
}

fn smoke_artifact(name: &str, layout: &str, lang: &str) -> String {
    format!("target/smoke-artifacts/m4-{name}-{layout}-{lang}.png")
}

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("create copied dir");
    for entry in fs::read_dir(src).expect("read src dir") {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if entry.file_type().expect("file type").is_dir() {
            copy_dir_recursive(&path, &target);
        } else {
            fs::copy(&path, &target).expect("copy file");
        }
    }
}

fn restore_dialog_env(root: &Path, variant: &ResticVariant) -> (DaemonRig, StdFakes, String) {
    restore_dialog_env_with(root, variant, |_| {})
}

fn restore_dialog_env_with(
    root: &Path,
    variant: &ResticVariant,
    extra: impl FnOnce(&Path),
) -> (DaemonRig, StdFakes, String) {
    let fakes = StdFakes::start_with(FakeSetup {
        active_network: Some("HomeWifi"),
        ..FakeSetup::default()
    });
    let rig = DaemonRig::start_on(
        root,
        variant,
        "",
        KESTIC_BUS_NAME,
        datetime!(2026-11-15 14:32:00 UTC),
        |o| {
            o.enable_scheduler = false;
            o.timezone = TimezoneSpec::System;
        },
    );
    let repo = root.join("repo-NAS");
    let (dest, password) =
        add_local_destination(&rig.daemon.client, &variant.bin, &repo, "NAS", |_| {});
    let backup = rig.add_backup_to(&dest, "Home", |_| {});
    let src = small_tree(&root.join("trees"));
    extra(&src);
    backup_dir(
        &variant.bin,
        &repo,
        &password,
        &src,
        &RawSnapshot {
            tag: &format!("kestic:{}", backup.id),
            time: "2026-11-15 12:00:00",
            host: "laptop",
        },
    );
    fs::write(src.join("a.txt"), "changed locally").expect("change a.txt");
    let release = format!("{}.restore", rig.wrapper.hold.display());
    (rig, fakes, release)
}

/// AC-M4-05-1, AC-M4-05-4, AC-M4-05-11, AC-M4-05-15 (c, e), AC-M9-217-2 (b):
/// keeps wide EN + DE light & dark `m4-restore-dialog-*-overwrite.png` (`1180x740`).
#[test]
fn ac_m4_05_1_4_11_15_restore_dialog() {
    run_isolated_test(
        "ac_m4_05_1_4_11_15_restore_dialog",
        "KESTIC_AC_M4_05_DIALOG_INNER",
        |root| {
            for (layout, lang, dark) in [
                ("wide", "en", false),
                ("wide", "de", false),
                ("narrow", "de", false),
                ("wide", "en", true),
                ("wide", "de", true),
            ] {
                let tag = if dark {
                    format!("dark-{layout}-{lang}")
                } else {
                    format!("{layout}-{lang}")
                };
                let sub = root.join(tag);
                fs::create_dir_all(&sub).expect("mkdir scene root");
                set_daemon_language(lang);
                let (rig, _fakes, release) = restore_dialog_env(&sub, &latest_variant());
                rig.wrapper.hold("restore");
                let cfg_dir = IsolatedEnv::adopt(root).cfg;
                set_dark_theme(&cfg_dir, dark);
                let shot = if dark {
                    "restore-dialog-dark"
                } else {
                    "restore-dialog"
                };
                let overwrite_shot =
                    format!("target/smoke-artifacts/m4-{shot}-{layout}-{lang}-overwrite.png");
                let mut env = vec![("KESTIC_SMOKE_RELEASE_FILE", release.as_str())];
                if dark {
                    env.push(DARK_ICON_THEME_ENV);
                    remove_smoke_png(&overwrite_shot);
                }
                if dark || layout == "wide" {
                    run_smoke(
                        root,
                        "m4-restore-dialog",
                        layout,
                        lang,
                        &smoke_artifact(shot, layout, lang),
                        &env,
                    );
                } else {
                    run_smoke_ephemeral(root, "m4-restore-dialog", layout, lang, &env);
                }
                set_dark_theme(&cfg_dir, false);
                if layout == "wide" {
                    assert_smoke_png(&overwrite_shot, (1180, 740));
                }
                rig.daemon.stop();
            }
        },
    );
}

#[test]
fn m4_s05_restore_dialog_shows_outcome_chips() {
    run_isolated_test(
        "m4_s05_restore_dialog_shows_outcome_chips",
        "KESTIC_M4_S05_CHIPS_SMOKE_INNER",
        |root| {
            for (layout, lang) in [("wide", "en"), ("narrow", "de")] {
                let sub = root.join(format!("{layout}-{lang}"));
                fs::create_dir_all(&sub).expect("mkdir scene root");
                set_daemon_language(lang);
                let (rig, _fakes, _) = restore_dialog_env(&sub, &latest_variant());
                let src = sub.join("trees").join("src");
                fs::remove_file(src.join("docs").join("x.txt")).expect("remove docs/x.txt");
                run_smoke_ephemeral(root, "m4-restore-chips", layout, lang, &[]);
                rig.daemon.stop();
            }
        },
    );
}

#[test]
fn m4_s05_restore_dialog_offers_the_folder_of_an_unmatchable_name() {
    run_isolated_test(
        "m4_s05_restore_dialog_offers_the_folder_of_an_unmatchable_name",
        "KESTIC_M4_S05_UNMATCHABLE_SMOKE_INNER",
        |root| {
            for lang in ["en", "de"] {
                let sub = root.join(lang);
                fs::create_dir_all(&sub).expect("mkdir scene root");
                let (rig, _fakes, _) = restore_dialog_env_with(&sub, &latest_variant(), |src| {
                    let name = OsStr::from_bytes(b"<b>bad<b>\xffname.txt");
                    fs::write(src.join(name), "x").expect("write a name that is not UTF-8");
                });
                run_smoke_ephemeral(root, "m4-restore-unmatchable", "wide", lang, &[]);
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M4-05-16 (f) and AC-M4-05-25 (c): folder note and translated refusal in restore dialog.
#[test]
fn ac_m4_05_16_25_restore_dialog_shows_folder_note_and_refusal() {
    run_isolated_test(
        "ac_m4_05_16_25_restore_dialog_shows_folder_note_and_refusal",
        "KESTIC_AC_M4_05_16_25_SMOKE_INNER",
        |root| {
            for lang in ["en", "de"] {
                let sub = root.join(lang);
                fs::create_dir_all(&sub).expect("mkdir scene root");
                set_daemon_language(lang);
                let (rig, _fakes, _) = restore_dialog_env(&sub, &latest_variant());
                let src = sub.join("trees").join("src");
                fs::remove_file(src.join("b.bin")).expect("remove b.bin");
                fs::create_dir_all(src.join("b.bin")).expect("folder in its place");
                fs::write(src.join("b.bin").join("keep.txt"), "keep").expect("content");
                run_smoke_ephemeral(root, "m4-restore-target-texts", "wide", lang, &[]);
                rig.daemon.stop();
            }
        },
    );
}

fn restore_mapping_env(root: &Path) -> (DaemonRig, StdFakes) {
    let fakes = StdFakes::start_with(FakeSetup {
        active_network: Some("HomeWifi"),
        ..FakeSetup::default()
    });
    let variant = latest_variant();
    let rig = DaemonRig::start_on(
        root,
        &variant,
        "",
        KESTIC_BUS_NAME,
        datetime!(2026-11-15 14:32:00 UTC),
        |o| {
            o.enable_scheduler = false;
            o.timezone = TimezoneSpec::System;
        },
    );
    let repo = root.join("repo-NAS");
    let (dest, password) =
        add_local_destination(&rig.daemon.client, &variant.bin, &repo, "NAS", |_| {});
    let backup = rig.add_backup_to(&dest, "Home", |_| {});
    let probe = backup_stdin(
        &variant.bin,
        &repo,
        &password,
        "probe.txt",
        "x",
        &RawSnapshot {
            tag: "probe",
            time: "2026-11-15 11:00:00",
            host: "old-laptop",
        },
    );
    let user = snapshot_username(&variant.bin, &repo, &password, &probe);
    backup_stdin(
        &variant.bin,
        &repo,
        &password,
        &format!("home/{user}/Dokumente/a.txt"),
        "hello",
        &RawSnapshot {
            tag: &format!("kestic:{}", backup.id),
            time: "2026-11-15 12:00:00",
            host: "old-laptop",
        },
    );
    let home = PathBuf::from(std::env::var_os("HOME").expect("HOME set"));
    fs::create_dir_all(home.join("Dokumente")).expect("mkdir Dokumente");
    (rig, fakes)
}

/// AC-M4-06-1: restore dialog offers mapped home folder and displays the mapping line.
#[test]
fn ac_m4_06_1_restore_dialog_shows_the_mapping() {
    run_isolated_test(
        "ac_m4_06_1_restore_dialog_shows_the_mapping",
        "KESTIC_AC_M4_06_1_SMOKE_INNER",
        |root| {
            for (layout, lang) in [("wide", "en"), ("narrow", "de")] {
                let sub = root.join(format!("{layout}-{lang}"));
                fs::create_dir_all(&sub).expect("mkdir scene root");
                set_daemon_language(lang);
                let (rig, _fakes) = restore_mapping_env(&sub);
                run_smoke(
                    root,
                    "m4-restore-mapping",
                    layout,
                    lang,
                    &smoke_artifact("restore-mapping", layout, lang),
                    &[],
                );
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M4-05-22 (b, c): restic source setting recommends the tested version behind 0.18.0.
#[test]
fn ac_m4_05_22_settings_recommend_the_tested_restic() {
    run_isolated_test(
        "ac_m4_05_22_settings_recommend_the_tested_restic",
        "KESTIC_AC_M4_05_22_SMOKE_INNER",
        |root| {
            for variant in restic_variants_all(VersionDependent::AcceptanceCriterion("AC-M4-05-22"))
            {
                let recommended = if variant.label.contains("0.18.0") {
                    "1"
                } else {
                    "0"
                };
                for lang in ["en", "de"] {
                    let sub = root.join(format!("{}-{lang}", variant.index));
                    fs::create_dir_all(&sub).expect("mkdir scene root");
                    let (rig, _fakes, _) = restore_dialog_env(&sub, &variant);
                    run_smoke(
                        root,
                        "m4-restic-recommended",
                        "wide",
                        lang,
                        &smoke_artifact(
                            &format!("settings-restic-{}", variant.index),
                            "wide",
                            lang,
                        ),
                        &[("KESTIC_SMOKE_EXPECT_RECOMMENDED", recommended)],
                    );
                    rig.daemon.stop();
                }
            }
        },
    );
}

fn unassigned_restore_env(root: &Path) -> (DaemonRig, StdFakes) {
    let fakes = StdFakes::start_with(FakeSetup {
        active_network: Some("HomeWifi"),
        ..FakeSetup::default()
    });
    let variant = latest_variant();
    let rig = DaemonRig::start_on(
        root,
        &variant,
        "",
        KESTIC_BUS_NAME,
        datetime!(2026-11-15 14:32:00 UTC),
        |o| {
            o.enable_scheduler = false;
            o.timezone = TimezoneSpec::System;
        },
    );
    let repo = root.join("repo-NAS");
    let (dest, password) =
        add_local_destination(&rig.daemon.client, &variant.bin, &repo, "NAS", |_| {});
    rig.add_backup_to(&dest, "Home", |_| {});
    let src = small_tree(&root.join("trees"));
    backup_dir(
        &variant.bin,
        &repo,
        &password,
        &src,
        &RawSnapshot {
            tag: "",
            time: "2026-11-08 21:14:00",
            host: "notebook",
        },
    );
    fs::write(src.join("a.txt"), "changed locally").expect("change a.txt");
    (rig, fakes)
}

/// AC-M4-07-2 (a), AC-M4-03-1 (a), AC-M4-05-1, AC-M4-05-4 (c): unassigned snapshot browse & restore.
#[test]
fn ac_m4_07_2_unassigned_snapshot_browses_and_restores_like_a_kestic_one() {
    run_isolated_test(
        "ac_m4_07_2_unassigned_snapshot_browses_and_restores_like_a_kestic_one",
        "KESTIC_AC_M4_07_2_SMOKE_INNER",
        |root| {
            for lang in ["en", "de"] {
                let sub = root.join(lang);
                fs::create_dir_all(&sub).expect("mkdir scene root");
                set_daemon_language(lang);
                let (rig, _fakes) = unassigned_restore_env(&sub);
                run_smoke_ephemeral(root, "m4-foreign-restore", "wide", lang, &[]);
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M4-05-26: «Restore All…» restores the whole snapshot without `--include`.
#[test]
fn ac_m4_05_26_restore_all_restores_the_whole_snapshot() {
    run_isolated_test(
        "ac_m4_05_26_restore_all_restores_the_whole_snapshot",
        "KESTIC_AC_M4_05_26_INNER",
        |root| {
            for lang in ["en", "de"] {
                let sub = root.join(lang);
                fs::create_dir_all(&sub).expect("mkdir scene root");
                set_daemon_language(lang);
                let (rig, _fakes, _release) = restore_dialog_env(&sub, &latest_variant());
                let src = sub.join("trees/src");
                run_smoke_ephemeral(root, "m4-restore-all", "wide", lang, &[]);
                let state = rig.daemon.client.get_state().expect("GetState");
                let restores: Vec<_> = state
                    .recent_runs
                    .iter()
                    .filter(|r| matches!(r.kind(), RunKind::Restore { .. }))
                    .collect();
                assert_eq!(restores.len(), 1, "(a) {lang}: one restore run");
                let args = &restores[0].commands().last().expect("restore command").args;
                assert!(
                    args.iter()
                        .any(|a| a.ends_with(&format!(":{}", src.display()))),
                    "(a) {lang}: restores the top folder of the snapshot: {args:?}"
                );
                assert!(
                    !args.iter().any(|a| a.starts_with("--include")),
                    "(a) {lang}: the whole snapshot, without --include: {args:?}"
                );
                let target = args
                    .iter()
                    .position(|a| a == "--target")
                    .and_then(|i| args.get(i + 1))
                    .map(PathBuf::from)
                    .expect("--target");
                for file in ["a.txt", "b.bin", "docs/x.txt", "docs/deep/y.txt", "empty"] {
                    assert!(
                        target.join(file).exists(),
                        "(a) {lang}: {file} restored into {}",
                        target.display()
                    );
                }
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M4-05-26 (a): «Restore All…» opened from a search hit and from a folder hit.
#[test]
fn ac_m4_05_26_restore_all_from_a_search_hit() {
    run_isolated_test(
        "ac_m4_05_26_restore_all_from_a_search_hit",
        "KESTIC_AC_M4_05_26_SEARCH_INNER",
        |root| {
            for lang in ["en", "de"] {
                let sub = root.join(lang);
                fs::create_dir_all(&sub).expect("mkdir scene root");
                set_daemon_language(lang);
                let (rig, _fakes) = restore_mapping_env(&sub);
                run_smoke_ephemeral(root, "m4-restore-all-from-search", "wide", lang, &[]);
                run_smoke_ephemeral(root, "m4-restore-all-from-folder-hit", "wide", lang, &[]);
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M4-05-27 & AC-M4-05-28: restore dialog Tab order and network folder refusal.
#[test]
fn ac_m4_05_27_and_28_restore_dialog_tab_order_and_network_folder() {
    run_isolated_test(
        "ac_m4_05_27_and_28_restore_dialog_tab_order_and_network_folder",
        "KESTIC_AC_M4_05_27_INNER",
        |root| {
            let (rig, _fakes, _release) = restore_dialog_env(root, &latest_variant());
            for lang in ["en", "de"] {
                run_smoke_ephemeral(root, "m4-restore-dialog-tab", "wide", lang, &[]);
                run_smoke_ephemeral(root, "m4-restore-network-folder", "wide", lang, &[]);
            }
            rig.daemon.stop();
        },
    );
}

/// AC-M4-05-29, AC-M4-05-30 (d), AC-M7-496-2/3: running and cancelled restore banner with speed.
#[test]
fn ac_m4_05_29_restore_banner_shows_running_and_cancelled() {
    run_isolated_test(
        "ac_m4_05_29_restore_banner_shows_running_and_cancelled",
        "KESTIC_AC_M4_05_29_INNER",
        |root| {
            for (layout, lang) in [("wide", "en"), ("narrow", "de")] {
                let sub = root.join(format!("{layout}-{lang}"));
                fs::create_dir_all(&sub).expect("mkdir scene root");
                set_daemon_language(lang);
                let (rig, _fakes, _release) = restore_dialog_env(&sub, &latest_variant());
                const MIB: u64 = 1024 * 1024;
                let line = |bytes: u64| {
                    format!(
                        "{{\"message_type\":\"status\",\"percent_done\":0.25,\
                         \"files_restored\":1,\"bytes_restored\":{bytes},\"total_bytes\":{}}}\n",
                        40 * MIB
                    )
                };
                rig.wrapper.hold_with_repeated_output("restore", &line(MIB));
                thread::scope(|scope| {
                    scope.spawn(|| {
                        const LIMIT: Duration = Duration::from_secs(90);
                        let started = Instant::now();
                        let wait_for_bytes = |bytes: u64| {
                            try_poll_every(
                                LIMIT.saturating_sub(started.elapsed()),
                                Duration::from_millis(100),
                                || {
                                    rig.daemon
                                        .client
                                        .get_state()
                                        .ok()
                                        .and_then(|state| state.overall.active_run_progress)
                                        .is_some_and(|p| p.bytes_done == bytes)
                                        .then_some(())
                                },
                            )
                            .unwrap_or_default();
                        };
                        wait_for_bytes(MIB);
                        fs::write(
                            format!("{}.restore.repeat", rig.wrapper.hold.display()),
                            line(5 * MIB),
                        )
                        .expect("write the next status line");
                        wait_for_bytes(5 * MIB);
                        rig.clock.advance(Duration::from_secs(1));
                    });
                    run_smoke_ephemeral(root, "m4-restore-banner", layout, lang, &[]);
                });
                rig.wrapper.release("restore");
                rig.daemon.stop();
            }
        },
    );
}

/// AC-M9-155-3 (a, e): running restore banner displays «3 errors» / «3 Fehler».
#[test]
fn ac_m9_155_3_restore_banner_live_error_count_smoke() {
    run_isolated_test(
        "ac_m9_155_3_restore_banner_live_error_count_smoke",
        "KESTIC_AC_M9_155_3_RESTORE_SMOKE_INNER",
        |root| {
            let stdout_line = concat!(
                r#"{"message_type":"status","percent_done":0.25,"files_restored":1,"#,
                r#""bytes_restored":1048576,"total_bytes":4194304,"seconds_elapsed":1}"#,
                "\n",
            );
            let stderr_lines = concat!(
                r#"{"message_type":"error","error":{"message":"open /a: no such file"},"during":"restore","item":"/a"}"#,
                "\n",
                r#"{"message_type":"error","error":{"message":"open /b: no such file"},"during":"restore","item":"/b"}"#,
                "\n",
                r#"{"message_type":"error","error":{"message":"open /c: no such file"},"during":"restore","item":"/c"}"#,
                "\n",
            );
            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                let sub = root.join(format!("{layout}-{lang}"));
                fs::create_dir_all(&sub).expect("mkdir scene root");
                set_daemon_language(lang);
                let (rig, _fakes, _release) = restore_dialog_env(&sub, &latest_variant());
                rig.wrapper
                    .hold_with_output_and_stderr("restore", stdout_line, stderr_lines);
                run_smoke(
                    root,
                    "m4-restore-banner-errors",
                    layout,
                    lang,
                    &smoke_artifact("restore-banner-errors", layout, lang),
                    &[],
                );
                rig.wrapper.release("restore");
                rig.daemon.stop();
            }
        },
    );
}

/// M6-S59: restore preview warns about mounts below the target without blocking «Restore Now».
#[test]
fn ac_m6_59_2_and_3_restore_dialog_mount_warning() {
    run_isolated_test(
        "ac_m6_59_2_and_3_restore_dialog_mount_warning",
        "KESTIC_M6_59_INNER",
        |root| {
            let fakes = StdFakes::start();
            let mounts = Arc::new(FakeMountInspector::new(FakeMountState {
                mountinfo: String::new(),
                device_uuids: HashMap::new(),
                empty_dirs: HashMap::new(),
            }));
            let mounts_for_rig = Arc::clone(&mounts);
            let rig = start_gui_rig_with(root, move |o| {
                o.enable_scheduler = false;
                o.mount_inspector = Some(mounts_for_rig);
            });
            let dest = rig.add_destination("NAS", |_| {});
            let home = rig.add_backup_to(&dest, "Home", |b| {
                b.run_conditions = RunConditions {
                    require_ac_power: false,
                    require_network: false,
                    ..RunConditions::default()
                };
            });
            let docs_dir = home.source.path.join("docs");
            let nas_dir = docs_dir.join("nas");
            fs::create_dir_all(&nas_dir).expect("create docs/nas dir");
            fs::write(docs_dir.join("readme.txt"), "kestic").expect("write readme");
            fs::write(nas_dir.join("photo.jpg"), "kestic").expect("write photo");
            let resolved_nas = fs::canonicalize(&nas_dir).unwrap_or(nas_dir);
            let resolved_outside = root.join("outside-mount");
            mounts.update(|st| {
                st.mountinfo = format!(
                    "25 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw\n\
                     101 25 0:45 / {} rw,relatime - nfs4 nas:/share rw\n\
                     102 25 8:17 / {} rw,relatime - ext4 /dev/sdb1 rw\n",
                    resolved_nas.display(),
                    resolved_outside.display(),
                );
            });
            rig.daemon
                .client
                .start_backup(home.id.as_str())
                .expect("start Home");
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(30),
                "Home ran",
                |s| {
                    let summary = backup_summary(s, &home.id);
                    summary.active_run.is_none()
                        && summary
                            .last_run
                            .as_ref()
                            .is_some_and(|run| run.status() == RunStatus::Ok)
                },
            );
            for (layout, lang) in [("wide", "en"), ("wide", "de")] {
                run_smoke(
                    root,
                    "m4-restore-mount-warning",
                    layout,
                    lang,
                    &format!("target/smoke-artifacts/m6-restore-mount-warning-{layout}-{lang}.png"),
                    &[],
                );
            }
            drop(fakes);
            rig.daemon.stop();
        },
    );
}

/// Issue #577: hide `Compare…` and `Delete…` on `RestoreSnapshotsPage` when shifted to the left
/// column, close right-hand sub-pages on context-menu actions, and clear stale modes across
/// EN/DE and wide/narrow using a single shared read-only daemon and 2 seeded snapshots.
#[test]
fn m8_s577_hide_actions_smoke() {
    run_isolated_test(
        "m8_s577_hide_actions_smoke",
        "KESTIC_M8_577_GUI_INNER",
        |root| {
            let smoke_rig =
                GuiSmokeRig::start_with(root, datetime!(2026-12-13 10:00:00 UTC), |o| {
                    o.enable_scheduler = false;
                });
            let rig = &smoke_rig.rig;
            let repo = root.join("repo-Local");
            let (dest, password) =
                add_local_destination(&rig.daemon.client, &rig.variant.bin, &repo, "Local", |_| {});
            let backup = rig.add_backup_to(&dest, "Home", |_| {});
            let src_dir = backup.source.path.clone();
            let tag = format!("kestic:{}", backup.id);
            for (name, bytes, time) in [
                ("a.bin", b"AAA".as_slice(), "2026-12-13 09:00:00"),
                ("b.bin", b"BBB".as_slice(), "2026-12-13 09:01:00"),
            ] {
                fs::write(src_dir.join(name), bytes).expect("write snapshot file");
                backup_dir(
                    &rig.variant.bin,
                    &repo,
                    &password,
                    &src_dir,
                    &RawSnapshot {
                        tag: &tag,
                        time,
                        host: "laptop",
                    },
                );
            }
            let scene = "m8-s577-hide-actions";
            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                run_smoke(
                    root,
                    scene,
                    layout,
                    lang,
                    &format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png"),
                    &[],
                );
            }
            smoke_rig.stop();
        },
    );
}

/// Issue #385 (`AC-M7-385-6`): multi-select «Delete Snapshots…», Esc exiting deleteMode,
/// HTML escaping (`V-06`), preview dialog with all-snapshots warning, NFR-08 default focus on
/// «Cancel», and single-snapshot context-menu delete across EN/DE & wide/narrow using 1 shared
/// daemon and a prebuilt 2-snapshot template repo copied per iteration.
#[test]
fn m7_s385_delete_snapshots_smoke() {
    run_isolated_test(
        "m7_s385_delete_snapshots_smoke",
        "KESTIC_M7_385_GUI_INNER",
        |root| {
            let smoke_rig =
                GuiSmokeRig::start_with(root, datetime!(2026-12-09 10:00:00 UTC), |o| {
                    o.enable_scheduler = false;
                });
            let rig = &smoke_rig.rig;
            let client = &rig.daemon.client;
            let tpl_repo = root.join("tpl-repo");
            let tpl = copy_template_repo(&rig.variant.bin, &tpl_repo);
            let src_dir = root.join("src");
            fs::create_dir_all(&src_dir).expect("mkdir src");
            let placeholder_dest = Destination::new(
                "Placeholder",
                DestinationKind::Local {
                    path: tpl_repo.clone(),
                },
            )
            .expect("placeholder dest");
            let mut backup = Backup::new(
                "Home <b>&amp;</b>",
                Source::folder(&src_dir),
                placeholder_dest.id,
            )
            .expect("backup");
            let tag = format!("kestic:{}", backup.id);
            for (name, bytes, time) in [
                ("a.bin", b"AAA".as_slice(), "2026-12-09 09:00:00"),
                ("b.bin", b"BBB".as_slice(), "2026-12-09 09:01:00"),
            ] {
                fs::write(src_dir.join(name), bytes).expect("write snapshot file");
                backup_dir(
                    &rig.variant.bin,
                    &tpl_repo,
                    &tpl.password,
                    &src_dir,
                    &RawSnapshot {
                        tag: &tag,
                        time,
                        host: "laptop",
                    },
                );
            }
            let scene = "m7-s385-delete-snapshots";
            let mut prev_ids: Option<(String, String)> = None;
            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                if let Some((old_bk, old_dest)) = prev_ids.take() {
                    client.remove_backup(&old_bk).expect("remove old backup");
                    client
                        .remove_destination(&old_dest)
                        .expect("remove old destination");
                    if let Err(err) = fs::remove_dir_all(root.join("cache").join("restic"))
                        && err.kind() != ErrorKind::NotFound
                    {
                        panic!("clear restic cache: {err}");
                    }
                }
                let iter_repo = root.join(format!("repo-{layout}-{lang}"));
                copy_dir_recursive(&tpl_repo, &iter_repo);
                let dest = Destination::new("Local", DestinationKind::Local { path: iter_repo })
                    .expect("iter dest");
                client
                    .add_destination(&dest, "connect", &tpl.password, &BackendSecrets::default())
                    .expect("add iter dest");
                backup.destination_id = dest.id.clone();
                let added_id = client.add_backup(&backup).expect("add iter backup");
                assert_eq!(added_id, backup.id.as_str(), "backup ID must stay fixed");
                prev_ids = Some((backup.id.as_str().to_string(), dest.id.as_str().to_string()));
                run_smoke(
                    root,
                    scene,
                    layout,
                    lang,
                    &format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png"),
                    &[],
                );
            }
            smoke_rig.stop();
        },
    );
}
