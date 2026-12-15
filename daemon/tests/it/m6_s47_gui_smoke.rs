// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S47 offscreen GUI smoke tests against an in-process daemon on an isolated session bus:
//! the checkbox «Only this file system», the notice of the path test and the mount points in the
//! preview. English and German.

use crate::common;

use common::m3::{M3Rig, StdFakes, backup_summary, latest_variant, wait_for_state};
use common::run_isolated_test;
use kestic_core::model::{RunConditions, RunStatus};
use kestic_core::mount::{FakeMountInspector, FakeMountState, MountInspector};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use time::macros::datetime;

/// The daemon of a test.
struct Rig {
    rig: M3Rig,
    _fakes: StdFakes,
}

fn start(root: &Path) -> Rig {
    let fakes = StdFakes::start();
    let rig = M3Rig::start_on(
        root,
        &latest_variant(),
        "",
        KESTIC_BUS_NAME,
        datetime!(2026-12-01 10:00:00 UTC),
        |o| o.enable_scheduler = false,
    );
    Rig { rig, _fakes: fakes }
}

fn no_conditions() -> RunConditions {
    RunConditions {
        require_ac_power: false,
        require_network: false,
        ..RunConditions::default()
    }
}

/// The destinations «NAS» and «Spare» (no backups, so it can be removed) and the backups «Home»
/// (run once, so that History holds a run) and «Photos» on «NAS».
fn rig_with_backups(root: &Path, one_file_system: bool) -> (Rig, PathBuf) {
    let r = start(root);
    let dest = r.rig.add_destination("NAS", |_| {});
    let home = r.rig.add_backup_to(&dest, "Home", |b| {
        b.run_conditions = no_conditions();
        b.excludes.one_file_system = one_file_system;
    });
    let src = home.source.path.clone();
    for i in 1..=6 {
        fs::write(src.join(format!("file-{i}.txt")), "kestic").expect("write source file");
    }
    r.rig.add_backup_to(&dest, "Photos", |b| {
        b.run_conditions = no_conditions();
    });
    r.rig.add_destination("Spare", |_| {});
    r.rig
        .daemon
        .client
        .start_backup(home.id.as_str())
        .expect("start Home");
    wait_for_state(
        &r.rig.daemon.client,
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
    (r, src)
}

fn smoke_to(
    root: &Path,
    scene: &str,
    layout: &str,
    lang: &str,
    out_path: &str,
    env: &[(&str, &str)],
) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_with_env(scene, layout, lang, out_path, &[], env);
}

fn smoke(root: &Path, scene: &str, layout: &str, lang: &str, env: &[(&str, &str)]) {
    let out = format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png");
    smoke_to(root, scene, layout, lang, &out, env);
}

const WIDE_EN_DE: &[(&str, &str)] = &[("wide", "en"), ("wide", "de")];

/// Runs `scene` against [`rig_with_backups`] for every pair of `runs`.
fn scene_with_backups(root: &Path, scene: &str, runs: &[(&str, &str)]) {
    let (r, source) = rig_with_backups(root, true);
    let source = source.to_string_lossy().into_owned();
    for (layout, lang) in runs {
        smoke(
            root,
            scene,
            layout,
            lang,
            &[("KESTIC_SMOKE_SOURCE", source.as_str())],
        );
    }
    r.rig.daemon.stop();
}

/// AC-M6-47-1 (a), AC-M6-47-3 (a): the excludes page shows «Only this file system» with its help
/// line, and a path test names the options it does not look at. English and German.
#[test]
fn ac_m6_47_1_checkbox_and_path_test_notice() {
    run_isolated_test(
        "ac_m6_47_1_checkbox_and_path_test_notice",
        "KESTIC_M6_47_1_INNER",
        |root| {
            let (r, _) = rig_with_backups(root, false);
            // The path test belongs to the expert part of the page.
            r.rig
                .daemon
                .client
                .set_expert_mode(true)
                .expect("SetExpertMode");
            for (layout, lang) in WIDE_EN_DE {
                smoke(root, "m6-forms-one-file-system", layout, lang, &[]);
            }
            r.rig.daemon.stop();
        },
    );
}

/// AC-M6-47-2 (a): the preview lists the mount points below the source and whether each is
/// backed up. English and German.
#[test]
fn ac_m6_47_2_preview_lists_mount_points() {
    run_isolated_test(
        "ac_m6_47_2_preview_lists_mount_points",
        "KESTIC_M6_47_2_INNER",
        |root| scene_with_backups(root, "m6-forms-preview-mounts", WIDE_EN_DE),
    );
}

/// AC-M6-47b-3 (a)(b): the wizard summary names mounts below the source as not backed up with a
/// fixed mountinfo, and shows no such line when there are none.
#[test]
fn ac_m6_47b_3_wizard_summary_names_excluded_mounts() {
    run_isolated_test(
        "ac_m6_47b_3_wizard_summary_names_excluded_mounts",
        "KESTIC_M6_47B_3_INNER",
        |root| {
            let fakes = StdFakes::start();
            let mounts = Arc::new(FakeMountInspector::new(FakeMountState::default()));
            let mounts_for_rig = Arc::clone(&mounts);
            let rig = M3Rig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 10:00:00 UTC),
                |o| {
                    o.enable_scheduler = false;
                    o.mount_inspector = Some(mounts_for_rig as Arc<dyn MountInspector>);
                },
            );
            let dest = rig.add_destination("NAS", |_| {});
            let home = rig.add_backup_to(&dest, "Home", |b| {
                b.run_conditions = no_conditions();
                b.excludes.one_file_system = true;
            });
            let source = home.source.path;
            fs::write(source.join("file-1.txt"), "kestic").expect("write source file");
            fs::create_dir_all(source.join("NAS")).expect("create NAS dir");
            let real_source = fs::canonicalize(&source).expect("canonical source");
            let nas_str = real_source.join("NAS").to_string_lossy().into_owned();
            let source_str = source.to_string_lossy().into_owned();

            // (a) With a mount below the source on another device, the wizard summary names it.
            mounts.update(|st| {
                st.mountinfo = format!(
                    "20 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n\
                     35 20 8:17 / {nas_str} rw,relatime shared:2 - fuse.sshfs nas:/share rw\n"
                );
            });
            for (layout, lang) in &[("wide", "en"), ("wide", "de"), ("narrow", "de")] {
                smoke(
                    root,
                    "m6-forms-wizard-mounts",
                    layout,
                    lang,
                    &[
                        ("KESTIC_SMOKE_SOURCE", source_str.as_str()),
                        ("KESTIC_SMOKE_EXPECT_MOUNT", "NAS"),
                    ],
                );
            }

            // (b) With no mount below the source, no such line is shown (keep wide-en.png from (a)).
            mounts.update(|st| {
                st.mountinfo =
                    "20 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n".to_string();
            });
            smoke_to(
                root,
                "m6-forms-wizard-mounts",
                "wide",
                "en",
                "target/smoke-artifacts/m6-forms-wizard-mounts-none-wide-en.png",
                &[
                    ("KESTIC_SMOKE_SOURCE", source_str.as_str()),
                    ("KESTIC_SMOKE_EXPECT_MOUNT", ""),
                ],
            );

            rig.daemon.stop();
            drop(fakes);
        },
    );
}

/// AC-M6-47c-3 (a): the preview with a mount under an excluded folder (fixed mountinfo) shows
/// «Not backed up (excluded)» / «Wird nicht gesichert (ausgeschlossen)». English and German.
#[test]
fn ac_m6_47c_3_preview_shows_excluded_mount_state() {
    run_isolated_test(
        "ac_m6_47c_3_preview_shows_excluded_mount_state",
        "KESTIC_M6_47C_3_INNER",
        |root| {
            let fakes = StdFakes::start();
            let mounts = Arc::new(FakeMountInspector::new(FakeMountState::default()));
            let mounts_for_rig = Arc::clone(&mounts);
            let rig = M3Rig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 10:00:00 UTC),
                |o| {
                    o.enable_scheduler = false;
                    o.mount_inspector = Some(mounts_for_rig as Arc<dyn MountInspector>);
                },
            );
            let dest = rig.add_destination("NAS", |_| {});
            let home = rig.add_backup_to(&dest, "Home", |b| {
                b.run_conditions = no_conditions();
                b.excludes.one_file_system = false;
            });
            let src = fs::canonicalize(&home.source.path).expect("canonical source");
            let excluded_parent = src.join("mounts");
            let excluded_mount = excluded_parent.join("nas");
            let empty_mount = src.join("empty_ok");
            fs::create_dir_all(&excluded_mount).expect("create excluded mount");
            fs::create_dir_all(&empty_mount).expect("create empty mount");
            fs::write(src.join("keep.txt"), "kestic").expect("write keep.txt");
            fs::write(excluded_mount.join("secret.txt"), "skip").expect("write secret.txt");

            let mut updated = home;
            updated.excludes.folders = vec![excluded_parent.to_string_lossy().into_owned()];
            let state = rig.daemon.client.get_state().expect("get_state");
            let rev = &backup_summary(&state, &updated.id).revision;
            rig.daemon
                .client
                .update_backup(&updated, rev)
                .expect("update backup excludes");

            mounts.update(|st| {
                st.mountinfo = format!(
                    "30 22 8:2 / {src} rw - ext4 /dev/sda2 rw\n\
                     31 30 8:3 / {excl} rw - ext4 /dev/sdb1 rw\n\
                     32 30 8:4 / {empty} rw - ext4 /dev/sdc1 rw\n",
                    src = src.display(),
                    excl = excluded_mount.display(),
                    empty = empty_mount.display(),
                );
            });

            for (layout, lang) in WIDE_EN_DE {
                smoke(root, "m6-forms-preview-excluded-mount", layout, lang, &[]);
            }
            rig.daemon.stop();
            drop(fakes);
        },
    );
}
/// AC-M6-47b-1 (a)(b) integration: saving a new backup from «Neues Backup» sets
/// `one_file_system = true`, handles CRLF exclude lines, and runs restic with `--one-file-system`.
#[test]
fn ac_m6_47b_1_new_backup_saves_one_file_system_and_runs_restic() {
    run_isolated_test(
        "ac_m6_47b_1_new_backup_saves_one_file_system_and_runs_restic",
        "KESTIC_M6_47B_1_INNER",
        |root| {
            let r = start(root);
            let _dest = r.rig.add_destination("NAS", |_| {});
            let source = root.join("wizard-src");
            fs::create_dir_all(&source).expect("create wizard-src");
            fs::write(source.join("hello.txt"), "kestic").expect("write hello.txt");
            let source_str = source.to_string_lossy().into_owned();

            smoke(
                root,
                "m6-forms-wizard-new-backup-save",
                "wide",
                "en",
                &[("KESTIC_SMOKE_SOURCE", source_str.as_str())],
            );

            let state = r.rig.daemon.client.get_state().expect("get_state");
            let saved = state
                .backups
                .iter()
                .find(|b| b.backup.name == "WizardOFS")
                .expect("WizardOFS backup saved");
            assert!(
                saved.backup.excludes.one_file_system,
                "(a) saved backup has one_file_system = true"
            );
            assert_eq!(
                saved.backup.excludes.lines,
                vec!["*.tmp".to_string(), ".cache".to_string()],
                "CRLF exclude lines are trimmed cleanly"
            );
            let backup_id = saved.backup.id.clone();

            let revision = saved.revision.clone();
            r.rig
                .daemon
                .client
                .update_backup(
                    &{
                        let mut b = saved.backup.clone();
                        b.run_conditions = no_conditions();
                        b
                    },
                    &revision,
                )
                .expect("disable run conditions");
            r.rig
                .daemon
                .client
                .start_backup(backup_id.as_str())
                .expect("start WizardOFS");
            wait_for_state(
                &r.rig.daemon.client,
                Duration::from_secs(30),
                "WizardOFS ran",
                |s| {
                    let summary = backup_summary(s, &backup_id);
                    summary.active_run.is_none()
                        && summary
                            .last_run
                            .as_ref()
                            .is_some_and(|run| run.status() == RunStatus::Ok)
                },
            );
            let state = r
                .rig
                .daemon
                .client
                .get_state()
                .expect("get_state after run");
            let run_id = backup_summary(&state, &backup_id)
                .last_run
                .as_ref()
                .expect("last_run")
                .id()
                .clone();
            let detail = r
                .rig
                .daemon
                .client
                .get_run_detail(run_id.as_str())
                .expect("get_run_detail");
            assert!(
                detail
                    .transparent_commands
                    .iter()
                    .any(|cmd| cmd.contains("--one-file-system")),
                "(b) backup call contains --one-file-system: {:?}",
                detail.transparent_commands
            );
            r.rig.daemon.stop();
        },
    );
}

/// AC-M6-47b-4 (a) integration: switching «Only this file system» off on «Vorlagen» and saving
/// removes `--one-file-system` from the next real restic backup call.
#[test]
fn ac_m6_47b_4_vorlagen_switch_off_and_save_removes_flag() {
    run_isolated_test(
        "ac_m6_47b_4_vorlagen_switch_off_and_save_removes_flag",
        "KESTIC_M6_47B_4_INNER",
        |root| {
            let (r, _src) = rig_with_backups(root, true);
            smoke(root, "m6-forms-vorlagen-save-off", "wide", "en", &[]);

            let state = r.rig.daemon.client.get_state().expect("get_state");
            let home = state
                .backups
                .iter()
                .find(|b| b.backup.name == "Home")
                .expect("Home backup");
            assert!(
                !home.backup.excludes.one_file_system,
                "one_file_system saved as false"
            );
            let home_id = home.backup.id.clone();

            r.rig
                .daemon
                .client
                .start_backup(home_id.as_str())
                .expect("start Home after save");
            wait_for_state(
                &r.rig.daemon.client,
                Duration::from_secs(30),
                "Home second run",
                |s| {
                    let summary = backup_summary(s, &home_id);
                    summary.active_run.is_none()
                        && summary
                            .last_run
                            .as_ref()
                            .is_some_and(|run| run.status() == RunStatus::Ok)
                        && s.recent_runs
                            .iter()
                            .filter(|run| run.backup_id() == Some(&home_id))
                            .count()
                            >= 2
                },
            );
            let state = r
                .rig
                .daemon
                .client
                .get_state()
                .expect("get_state after 2nd run");
            let run_id = backup_summary(&state, &home_id)
                .last_run
                .as_ref()
                .expect("last_run")
                .id()
                .clone();
            let detail = r
                .rig
                .daemon
                .client
                .get_run_detail(run_id.as_str())
                .expect("get_run_detail");
            assert!(
                detail
                    .transparent_commands
                    .iter()
                    .any(|cmd| cmd.contains(" backup ")),
                "second run must record a backup command: {:?}",
                detail.transparent_commands
            );
            assert!(
                !detail
                    .transparent_commands
                    .iter()
                    .any(|cmd| cmd.contains("--one-file-system")),
                "(a) next call has no --one-file-system: {:?}",
                detail.transparent_commands
            );
            r.rig.daemon.stop();
        },
    );
}
