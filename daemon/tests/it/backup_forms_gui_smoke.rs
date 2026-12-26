// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Consolidated offscreen GUI smoke suite for backup creation/editing wizards, schedule and
//! run-conditions editors, metadata-pending indicators, folder dialogs, one-file-system mount
//! notices, hourly hints, and «View last run».

use crate::common;
use common::daemon_rig::{DEFAULT_RIG_TIME, DaemonRig, GuiSmokeRig, start_gui_rig};
use common::fakes::{FakeSetup, FakeUDisks2Filesystem, FakeUDisks2Handle, StdFakes};
use common::fixtures::{add_folder_backup, add_local_destination, connect_rest_repo};
use common::isolation::latest_variant;
use common::state_wait::{UpdateNow, backup_summary, no_run_conditions, wait_for_state};
use common::{ResticRig, execute_backup, find_kestic_binary, latest_restic, run_isolated_test};
use kestic_core::config::{AppConfig, save_config};
use kestic_core::model::{
    Backup, BackupId, Destination, DestinationKind, KeepCount, ResticProvider, RetentionPolicy,
    Run, RunConditions, RunKind, RunStatus, Schedule, Source, TimeOfDay,
};
use kestic_core::mount::{FakeMountInspector, FakeMountState, MountInspector};
use kestic_core::run::history::RunHistory;
use kestic_core::schedule::scheduler::PauseDuration;
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::config::load_config;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext, SmokeFixture};
use kestic_test_support::password::strong_password;
use kestic_test_support::tools::RestServerGuard;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;
use time::OffsetDateTime;
use time::macros::datetime;

const WIDE_EN_DE: &[(&str, &str)] = &[("wide", "en"), ("wide", "de")];
const WRITE_TIMEOUT: Duration = Duration::from_secs(60);

fn run_smoke(
    root: &Path,
    scenario: &str,
    layout: &str,
    lang: &str,
    shot: &str,
    env: &[(&str, &str)],
) {
    let iso = IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    SmokeContext {
        kestic_bin: &find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_with_env(scenario, layout, lang, shot, &[], env);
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

fn smoke_named(root: &Path, scene: &str, layout: &str, lang: &str, env: &[(&str, &str)]) {
    let out = format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png");
    run_smoke(root, scene, layout, lang, &out, env);
}

fn m3_artifact(name: &str, layout: &str, lang: &str) -> String {
    format!("target/smoke-artifacts/m3-{name}-{layout}-{lang}.png")
}

fn gui_fakes(on_battery: bool, known_networks: &[&str]) -> StdFakes {
    StdFakes::start_with(FakeSetup {
        on_battery,
        active_network: Some("HomeWifi"),
        known_networks,
        ..FakeSetup::default()
    })
}

fn start_rig(root: &Path, start: OffsetDateTime, enable_scheduler: bool) -> DaemonRig {
    DaemonRig::start_on(root, &latest_variant(), "", KESTIC_BUS_NAME, start, |o| {
        o.enable_scheduler = enable_scheduler;
    })
}

fn saved_backup(rig: &DaemonRig, id: &BackupId) -> Backup {
    load_config(&rig.daemon.config_path)
        .expect("load config")
        .backups
        .into_iter()
        .find(|b| &b.id == id)
        .expect("saved backup present")
}

fn network_editor_env(root: &Path) -> (DaemonRig, StdFakes, RestServerGuard, BackupId) {
    let fakes = gui_fakes(false, &["HomeWifi", "OfficeWifi"]);
    let rig = start_rig(root, DEFAULT_RIG_TIME, false);
    let server = RestServerGuard::start_no_auth(&root.join("rest-data"));
    let dest = Destination::new(
        "Network Vault",
        DestinationKind::Rest {
            url: server.url.clone(),
            username: None,
        },
    )
    .expect("rest dest");
    connect_rest_repo(&rig.daemon.client, &rig.variant.bin, &server, &dest);
    let id = rig.add_backup_to(&dest, "Documents", |_| {}).id;
    (rig, fakes, server, id)
}

fn editor_env(root: &Path) -> (DaemonRig, StdFakes, Destination, BackupId) {
    let fakes = gui_fakes(false, &["HomeWifi", "OfficeWifi"]);
    let rig = start_rig(root, DEFAULT_RIG_TIME, false);
    let dest = rig.add_destination("Editor Vault", |_| {});
    let id = rig.add_backup_to(&dest, "Documents", |_| {}).id;
    (rig, fakes, dest, id)
}

fn assert_single_snapshot(restic: &Path, repo_str: &str, repo_pw: &str, root: &Path) {
    let cache_dir = common::restic_cache_dir(root);
    let snap_out = Command::new(restic)
        .args(["-r", repo_str, "snapshots", "--json"])
        .env("RESTIC_PASSWORD", repo_pw)
        .env("RESTIC_CACHE_DIR", &cache_dir)
        .output()
        .expect("run real restic snapshots --json");
    assert!(
        snap_out.status.success(),
        "restic snapshots failed: {}",
        String::from_utf8_lossy(&snap_out.stderr)
    );
    let snaps: serde_json::Value =
        serde_json::from_slice(&snap_out.stdout).expect("parse restic snapshots JSON");
    let snap_arr = snaps.as_array().expect("snapshots JSON array");
    assert_eq!(
        snap_arr.len(),
        1,
        "expected exactly 1 real restic snapshot on disk, got {snap_arr:?}"
    );
}

#[test]
fn m1_gui_e2e_create_destination_and_backup_with_real_restic() {
    let fx = SmokeFixture::new("e2e-wizard", latest_restic());
    let (restic, iso) = (&fx.restic, &fx.iso);
    let repo_dir = iso.root.join("e2e-repo");
    let src_dir = iso.root.join("e2e-source");
    fs::create_dir_all(&repo_dir).expect("mkdir repo_dir");
    fs::create_dir_all(&src_dir).expect("mkdir src_dir");
    fs::write(src_dir.join("hello.txt"), b"hello from kestic e2e\n").expect("write test file");
    let _daemon = fx.daemon("en");
    let repo_pw = strong_password();
    let repo_str = repo_dir.to_string_lossy().into_owned();
    let src_str = src_dir.to_string_lossy().into_owned();
    fx.ctx().run_ephemeral_with_env(
        "e2e-wizard-backup",
        "wide",
        "en",
        &[],
        &[
            ("KESTIC_SMOKE_REPO_DIR", &repo_str),
            ("KESTIC_SMOKE_SRC_DIR", &src_str),
            ("KESTIC_SMOKE_REPO_PASSWORD", &repo_pw),
        ],
    );
    let cfg = load_config(&iso.config_path()).expect("load saved config");
    assert_eq!(cfg.destinations.len(), 1, "expected 1 saved destination");
    assert_eq!(cfg.destinations[0].name, "E2E Local Repo");
    assert_eq!(cfg.backups.len(), 1, "expected 1 saved backup");
    assert_single_snapshot(restic, &repo_str, &repo_pw, &iso.root);
}

#[test]
fn m1_gui_e2e_setup_first_backup_with_real_restic() {
    let fx = SmokeFixture::new("e2e-first-backup", latest_restic());
    let (restic, iso) = (&fx.restic, &fx.iso);
    let repo_dir = iso.root.join("first-repo");
    let src_dir = iso.root.join("first-source");
    fs::create_dir_all(&repo_dir).expect("mkdir repo_dir");
    fs::create_dir_all(&src_dir).expect("mkdir src_dir");
    fs::write(src_dir.join("first.txt"), b"hello first backup\n").expect("write test file");
    let _daemon = fx.daemon("en");
    let repo_pw = strong_password();
    let repo_str = repo_dir.to_string_lossy().into_owned();
    let src_str = src_dir.to_string_lossy().into_owned();
    fx.ctx().run_ephemeral_with_env(
        "e2e-first-backup",
        "wide",
        "en",
        &[],
        &[
            ("KESTIC_SMOKE_REPO_DIR", &repo_str),
            ("KESTIC_SMOKE_SRC_DIR", &src_str),
            ("KESTIC_SMOKE_REPO_PASSWORD", &repo_pw),
        ],
    );
    let cfg = load_config(&iso.config_path()).expect("load saved config");
    assert_eq!(cfg.destinations.len(), 1, "expected 1 saved destination");
    assert_eq!(cfg.destinations[0].name, "First Local Repo");
    assert_eq!(cfg.backups.len(), 1, "expected 1 saved backup");
    assert_single_snapshot(restic, &repo_str, &repo_pw, &iso.root);
}

fn seed_reinit_fixture(fx: &SmokeFixture) -> PathBuf {
    let (iso, restic) = (&fx.iso, fx.restic.as_path());
    let repo_dir = iso.root.join("repo-primary");
    let src_dir = iso.root.join("source-docs");
    fs::create_dir_all(&src_dir).expect("mkdir src");
    fs::write(src_dir.join("notes.txt"), b"Hello Kestic M1!").expect("write sample doc");
    let rig = ResticRig::new(&iso.root, restic, datetime!(2026-11-16 12:00:00 UTC));
    let runtime = rig.runtime();
    let (dest, repo_pw) = rig.local_repo("Local Vault", &repo_dir);
    fx.keyring.store_secret(dest.id.as_str(), "repo", &repo_pw);
    let backup = Backup::new("Documents", Source::folder(&src_dir), dest.id.clone()).expect("bk");
    let res = execute_backup(
        &backup,
        &dest,
        &iso.state_kestic_dir(),
        &runtime,
        None,
        &[],
        |_| {},
    )
    .expect("execute backup");
    assert_eq!(res.exit_code, 0);
    let mut run = Run::new_backup(&rig.clock, &backup).expect("run");
    run.push_command(res.command_record);
    run.finish_ok(&rig.clock, Some(0)).expect("finish ok");
    RunHistory::open(&iso.state_kestic_dir())
        .expect("open history")
        .upsert_run(&run, &[])
        .expect("upsert run");
    let cfg = AppConfig {
        restic_provider: ResticProvider::Custom {
            path: restic.to_path_buf(),
        },
        destinations: vec![dest],
        backups: vec![backup],
        ..AppConfig::default()
    };
    save_config(&iso.config_path(), &cfg).expect("save config");
    repo_dir
}

#[test]
fn m1_gui_e2e_destination_edit_reinit_and_nested_wizard_single_column() {
    let fx = SmokeFixture::new("e2e-edit-reinit", latest_restic());
    let repo_dir = seed_reinit_fixture(&fx);
    fs::remove_dir_all(&repo_dir).expect("remove repo_dir");
    fs::create_dir_all(&repo_dir).expect("recreate empty repo_dir");
    assert!(
        !repo_dir.join("config").exists(),
        "repo config must be absent before UI edit re-init"
    );
    let _daemon = fx.daemon("en");
    fx.ctx()
        .run_ephemeral("e2e-edit-reinit-and-nested-wizard", "wide", "en", &[]);
    assert!(
        repo_dir.join("config").is_file(),
        "saving DestinationEditPage after switching to Create New Repository must initialize real restic repo"
    );
}

/// Consolidated schedule editor suite on one shared `editor_env`:
/// - AC-M3-14-1: preselects daily 12:00 and offers all frequencies (keeps canonical
///   `m3-schedule-defaults-wide-en.png` referenced by `packaging/screenshots.tsv`).
/// - AC-M3-14-2, AC-M3-14-6, AC-M6-34-3 (a): blocks invalid input (no weekday / every 0 days).
/// - AC-M3-14-8 (d), AC-M3-14-9, AC-M6-34-2 (c), AC-M6-34-4 (b): unsaved prompt & save persistence.
#[test]
fn m3_14_1_2_6_8_9_schedule_editor_suite() {
    run_isolated_test(
        "m3_14_1_2_6_8_9_schedule_editor_suite",
        "KESTIC_M3_GUI_SCHED_DEFAULTS_INNER",
        |root| {
            let (rig, _fakes, _dest, id) = editor_env(root);
            assert_eq!(
                saved_backup(&rig, &id).schedule,
                Schedule::Daily {
                    time: TimeOfDay::NOON,
                },
                "AC-M3-14-1: a new backup starts with daily 12:00"
            );
            for lang in ["en", "de"] {
                run_smoke(
                    root,
                    "m3-schedule-editor-defaults",
                    "wide",
                    lang,
                    &m3_artifact("schedule-defaults", "wide", lang),
                    &[],
                );
            }
            let before = fs::read(&rig.daemon.config_path).expect("read config");
            for lang in ["en", "de"] {
                run_smoke_ephemeral(root, "m3-schedule-editor-validation", "wide", lang, &[]);
            }
            assert_eq!(
                fs::read(&rig.daemon.config_path).expect("read config"),
                before,
                "AC-M3-14-2: invalid or unsaved input must never reach config.toml"
            );
            assert!(matches!(
                saved_backup(&rig, &id).schedule,
                Schedule::Daily { .. }
            ));
            run_smoke_ephemeral(root, "m3-schedule-editor-unsaved", "wide", "en", &[]);
            let saved = saved_backup(&rig, &id);
            assert!(
                matches!(
                    saved.schedule,
                    Schedule::EveryNDays {
                        interval_days: 4,
                        time: TimeOfDay::NOON,
                        ..
                    }
                ),
                "AC-M3-14-9: expected EveryNDays(4) persisted: {:?}",
                saved.schedule
            );
            let mut reset = saved;
            reset.schedule = Schedule::Daily {
                time: TimeOfDay::NOON,
            };
            rig.daemon
                .client
                .update_backup_now(&reset)
                .expect("reset backup");
            run_smoke_ephemeral(root, "m3-schedule-editor-unsaved", "wide", "de", &[]);
            assert!(matches!(
                saved_backup(&rig, &id).schedule,
                Schedule::EveryNDays {
                    interval_days: 4,
                    ..
                }
            ));
            rig.daemon.stop();
        },
    );
}

/// Consolidated run-conditions editor suite on one shared daemon:
/// - AC-M3-14-3, AC-M3-14-6: defaults to AC power and network on a network destination.
/// - AC-M3-14-9: asks before leaving, discard keeps config, save persists metered + allowed WiFi.
/// - On a local destination, network conditions are hidden with a hint and not dirty.
#[test]
fn m3_14_3_6_9_conditions_editor_suite() {
    run_isolated_test(
        "m3_14_3_6_9_conditions_editor_suite",
        "KESTIC_M3_GUI_COND_DEFAULTS_INNER",
        |root| {
            let (rig, _fakes, _server, id) = network_editor_env(root);
            assert_eq!(
                saved_backup(&rig, &id).run_conditions,
                RunConditions::default(),
                "AC-M3-14-3: a new backup starts with the default run conditions"
            );
            for lang in ["en", "de"] {
                run_smoke(
                    root,
                    "m3-conditions-editor-defaults",
                    "wide",
                    lang,
                    &m3_artifact("conditions-defaults", "wide", lang),
                    &[],
                );
            }
            run_smoke_ephemeral(root, "m3-conditions-editor-unsaved", "wide", "en", &[]);
            let saved = saved_backup(&rig, &id);
            assert!(
                saved.run_conditions.skip_on_metered_network,
                "AC-M3-14-9: expected skip_on_metered_network=true persisted"
            );
            assert_eq!(
                saved.run_conditions.allowed_networks,
                vec!["HomeWifi".to_string()],
                "AC-M3-14-9: expected HomeWifi persisted"
            );
            let mut reset = saved;
            reset.run_conditions = RunConditions::default();
            rig.daemon
                .client
                .update_backup_now(&reset)
                .expect("reset backup");
            run_smoke_ephemeral(root, "m3-conditions-editor-unsaved", "wide", "de", &[]);
            assert!(
                saved_backup(&rig, &id)
                    .run_conditions
                    .skip_on_metered_network
            );
            rig.daemon
                .client
                .remove_backup(id.as_str())
                .expect("remove REST backup");
            let local_dest = rig.add_destination("Local Editor Vault", |_| {});
            rig.add_backup_to(&local_dest, "Local Documents", |_| {});
            for lang in ["en", "de"] {
                run_smoke_ephemeral(root, "m3-conditions-editor-local", "wide", lang, &[]);
            }
            rig.daemon.stop();
        },
    );
}

/// Issue #376: backup row/detail show «Metadata pending» while `meta_pending` is true and hide
/// it once written; History and RunDetail show `RunKind::Meta` with a backup reference.
#[test]
fn ac_m6_04_gui_meta_pending_and_history() {
    run_isolated_test(
        "ac_m6_04_gui_meta_pending_and_history",
        "KESTIC_M6_04_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start_on(
                root,
                &latest_variant(),
                "M604GUI",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 09:00:00 UTC),
                |o| o.enable_meta_snapshots = true,
            );
            let mut rest = RestServerGuard::start_no_auth(&rig.root.join(&rig.sub).join("rest"));
            let dest = Destination::new(
                "Rest",
                DestinationKind::Rest {
                    url: rest.url.clone(),
                    username: None,
                },
            )
            .expect("rest destination");
            connect_rest_repo(&rig.daemon.client, &rig.variant.bin, &rest, &dest);
            let backup = rig.add_backup_to(&dest, "Documents", |_| {});
            let client = &rig.daemon.client;
            wait_for_state(client, WRITE_TIMEOUT, "initial metadata run", |s| {
                !backup_summary(s, &backup.id).meta_pending
                    && s.recent_runs.iter().any(|r| {
                        matches!(r.kind(), RunKind::Meta { backup_id: Some(b) } if b == backup.id)
                            && r.status() == RunStatus::Ok
                    })
            });
            let meta_run_id = client
                .get_state()
                .expect("GetState")
                .recent_runs
                .into_iter()
                .find(|r| {
                    matches!(r.kind(), RunKind::Meta { backup_id: Some(b) } if b == backup.id)
                        && r.status() == RunStatus::Ok
                })
                .expect("meta run")
                .id()
                .clone();
            client
                .pause_backup(backup.id.as_str(), &PauseDuration::Hours { hours: 1 })
                .expect("PauseBackup");
            rest.stop();
            let mut current = client
                .get_state()
                .expect("GetState")
                .backups
                .into_iter()
                .find(|b| b.backup.id == backup.id)
                .expect("backup summary");
            current.backup.schedule = Schedule::Daily {
                time: TimeOfDay::new(23, 15).expect("valid time"),
            };
            client
                .update_backup(&current.backup, &current.revision)
                .expect("UpdateBackup");
            assert!(
                backup_summary(&client.get_state().expect("GetState"), &backup.id).meta_pending,
                "meta_pending must be true while destination is stopped"
            );
            let env = [("KESTIC_SMOKE_META_RUN_ID", meta_run_id.as_str())];
            for (layout, lang) in [("wide", "en"), ("narrow", "de")] {
                smoke_named(root, "m6-forms-meta-pending", layout, lang, &env);
            }
            rest = rest.restart();
            client
                .resume_backup(backup.id.as_str())
                .expect("ResumeBackup");
            client.check_availability(true).expect("CheckAvailability");
            wait_for_state(
                client,
                WRITE_TIMEOUT,
                "metadata written after restart",
                |s| !backup_summary(s, &backup.id).meta_pending,
            );
            smoke_named(root, "m6-forms-meta-cleared", "wide", "en", &[]);
            drop(rest);
            rig.daemon.stop();
        },
    );
}

/// AC-M6-31-1: folder dialog opens at the chosen drive's mount point or current local path.
#[test]
fn ac_m6_31_1_folder_dialog_starts_on_the_drive() {
    run_isolated_test(
        "ac_m6_31_1_folder_dialog_starts_on_the_drive",
        "KESTIC_M6_31_1_INNER",
        |root| {
            let mount = root.join("media").join("USB-Disk");
            fs::create_dir_all(&mount).expect("mkdir mount point");
            let udisks = FakeUDisks2Handle::start();
            udisks.add_filesystem(FakeUDisks2Filesystem {
                device_name: "sdb1".to_string(),
                label: "USB-Disk".to_string(),
                uuid: "uuid-sdb1".to_string(),
                mount_points: vec![mount.to_string_lossy().into_owned()],
                drive_name: "drive_sdb1".to_string(),
                size_bytes: 64_000_000_000,
                removable: true,
                connection_bus: "usb".to_string(),
            });
            let _fakes = StdFakes::start_with(FakeSetup::default());
            let rig = start_gui_rig(root);
            let repo = root.join("Backups 2026").join("repo");
            let (dest, _) =
                add_local_destination(&rig.daemon.client, &rig.variant.bin, &repo, "Disk", |_| {});
            for (layout, lang) in [("wide", "en"), ("narrow", "de")] {
                run_smoke_ephemeral(
                    root,
                    "m6-form-folder-drive",
                    layout,
                    lang,
                    &[
                        ("KESTIC_SMOKE_DRIVE_MOUNT", &mount.to_string_lossy()),
                        ("KESTIC_SMOKE_DEST_ID", dest.id.as_str()),
                        ("KESTIC_SMOKE_DEST_PATH", &repo.to_string_lossy()),
                    ],
                );
            }
            rig.daemon.stop();
        },
    );
}

/// AC-M6-31-2: folder dialogs start at their current value (including spaces) or home folder.
#[test]
fn ac_m6_31_2_folder_dialog_starts_at_the_current_value() {
    run_isolated_test(
        "ac_m6_31_2_folder_dialog_starts_at_the_current_value",
        "KESTIC_M6_31_2_INNER",
        |root| {
            let _fakes = StdFakes::start_with(FakeSetup::default());
            let rig = start_gui_rig(root);
            let (dest, _) = add_local_destination(
                &rig.daemon.client,
                &rig.variant.bin,
                &root.join("repo"),
                "Disk",
                |_| {},
            );
            let source = root.join("src");
            let backup = add_folder_backup(&rig.daemon.client, &source, &dest.id, "Docs", |_| {});
            let folder = root.join("Fotos 2026");
            fs::create_dir_all(&folder).expect("mkdir folder");
            for (layout, lang) in [("wide", "en"), ("narrow", "de")] {
                run_smoke_ephemeral(
                    root,
                    "m6-form-folder-current",
                    layout,
                    lang,
                    &[
                        ("KESTIC_SMOKE_FOLDER", &folder.to_string_lossy()),
                        ("KESTIC_SMOKE_BACKUP_ID", backup.id.as_str()),
                        ("KESTIC_SMOKE_SOURCE", &source.to_string_lossy()),
                    ],
                );
            }
            rig.daemon.stop();
        },
    );
}

fn rig_with_backups(root: &Path, one_file_system: bool) -> (GuiSmokeRig, PathBuf) {
    let r = GuiSmokeRig::start(root);
    let dest = r.rig.add_destination("NAS", |_| {});
    let home = r.rig.add_backup_to(&dest, "Home", |b| {
        b.run_conditions = no_run_conditions();
        b.excludes.one_file_system = one_file_system;
    });
    let src = home.source.path.clone();
    for i in 1..=6 {
        fs::write(src.join(format!("file-{i}.txt")), "kestic").expect("write source file");
    }
    r.rig.add_backup_to(&dest, "Photos", |b| {
        b.run_conditions = no_run_conditions();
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

/// AC-M6-47-1 (a), AC-M6-47-3 (a): «Only this file system» checkbox and path-test notice.
#[test]
fn ac_m6_47_1_checkbox_and_path_test_notice() {
    run_isolated_test(
        "ac_m6_47_1_checkbox_and_path_test_notice",
        "KESTIC_M6_47_1_INNER",
        |root| {
            let (r, _) = rig_with_backups(root, false);
            r.rig
                .daemon
                .client
                .set_expert_mode(true)
                .expect("SetExpertMode");
            for &(layout, lang) in WIDE_EN_DE {
                smoke_named(root, "m6-forms-one-file-system", layout, lang, &[]);
            }
            r.rig.daemon.stop();
        },
    );
}

/// AC-M6-47-2 (a): preview lists mount points below the source and whether each is backed up.
#[test]
fn ac_m6_47_2_preview_lists_mount_points() {
    run_isolated_test(
        "ac_m6_47_2_preview_lists_mount_points",
        "KESTIC_M6_47_2_INNER",
        |root| {
            let (r, source) = rig_with_backups(root, true);
            let source = source.to_string_lossy().into_owned();
            for &(layout, lang) in WIDE_EN_DE {
                smoke_named(
                    root,
                    "m6-forms-preview-mounts",
                    layout,
                    lang,
                    &[("KESTIC_SMOKE_SOURCE", source.as_str())],
                );
            }
            r.rig.daemon.stop();
        },
    );
}

/// AC-M6-47b-3 (a)(b): wizard summary names excluded mounts below the source or hides the line.
#[test]
fn ac_m6_47b_3_wizard_summary_names_excluded_mounts() {
    run_isolated_test(
        "ac_m6_47b_3_wizard_summary_names_excluded_mounts",
        "KESTIC_M6_47B_3_INNER",
        |root| {
            let mounts = Arc::new(FakeMountInspector::new(FakeMountState::default()));
            let mounts_for_rig = Arc::clone(&mounts);
            let smoke_rig = GuiSmokeRig::start_with(root, DEFAULT_RIG_TIME, |o| {
                o.enable_scheduler = false;
                o.mount_inspector = Some(mounts_for_rig as Arc<dyn MountInspector>);
            });
            let fakes = smoke_rig._fakes;
            let rig = smoke_rig.rig;
            let dest = rig.add_destination("NAS", |_| {});
            let home = rig.add_backup_to(&dest, "Home", |b| {
                b.run_conditions = no_run_conditions();
                b.excludes.one_file_system = true;
            });
            let source = home.source.path;
            fs::write(source.join("file-1.txt"), "kestic").expect("write source file");
            fs::create_dir_all(source.join("NAS")).expect("create NAS dir");
            let real_source = fs::canonicalize(&source).expect("canonical source");
            let nas_str = real_source.join("NAS").to_string_lossy().into_owned();
            let source_str = source.to_string_lossy().into_owned();
            mounts.update(|st| {
                st.mountinfo = format!(
                    "20 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n\
                     35 20 8:17 / {nas_str} rw,relatime shared:2 - fuse.sshfs nas:/share rw\n"
                );
            });
            for (layout, lang) in [("wide", "en"), ("wide", "de"), ("narrow", "de")] {
                smoke_named(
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
            mounts.update(|st| {
                st.mountinfo =
                    "20 1 8:1 / / rw,relatime shared:1 - ext4 /dev/sda1 rw\n".to_string();
            });
            run_smoke(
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

/// AC-M6-47c-3 (a): preview shows excluded mount state under an excluded folder.
#[test]
fn ac_m6_47c_3_preview_shows_excluded_mount_state() {
    run_isolated_test(
        "ac_m6_47c_3_preview_shows_excluded_mount_state",
        "KESTIC_M6_47C_3_INNER",
        |root| {
            let mounts = Arc::new(FakeMountInspector::new(FakeMountState::default()));
            let mounts_for_rig = Arc::clone(&mounts);
            let smoke_rig = GuiSmokeRig::start_with(root, DEFAULT_RIG_TIME, |o| {
                o.enable_scheduler = false;
                o.mount_inspector = Some(mounts_for_rig as Arc<dyn MountInspector>);
            });
            let fakes = smoke_rig._fakes;
            let rig = smoke_rig.rig;
            let dest = rig.add_destination("NAS", |_| {});
            let home = rig.add_backup_to(&dest, "Home", |b| {
                b.run_conditions = no_run_conditions();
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
            for &(layout, lang) in WIDE_EN_DE {
                smoke_named(root, "m6-forms-preview-excluded-mount", layout, lang, &[]);
            }
            rig.daemon.stop();
            drop(fakes);
        },
    );
}

/// AC-M6-47b-1 (a)(b): saving a new backup sets `one_file_system = true` and passes `--one-file-system`.
#[test]
fn ac_m6_47b_1_new_backup_saves_one_file_system_and_runs_restic() {
    run_isolated_test(
        "ac_m6_47b_1_new_backup_saves_one_file_system_and_runs_restic",
        "KESTIC_M6_47B_1_INNER",
        |root| {
            let r = GuiSmokeRig::start(root);
            let _dest = r.rig.add_destination("NAS", |_| {});
            let source = root.join("wizard-src");
            fs::create_dir_all(&source).expect("create wizard-src");
            fs::write(source.join("hello.txt"), "kestic").expect("write hello.txt");
            let source_str = source.to_string_lossy().into_owned();
            smoke_named(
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
            let mut b = saved.backup.clone();
            b.run_conditions = no_run_conditions();
            r.rig
                .daemon
                .client
                .update_backup(&b, &revision)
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

/// AC-M6-47b-4 (a): switching «Only this file system» off removes `--one-file-system`.
#[test]
fn ac_m6_47b_4_vorlagen_switch_off_and_save_removes_flag() {
    run_isolated_test(
        "ac_m6_47b_4_vorlagen_switch_off_and_save_removes_flag",
        "KESTIC_M6_47B_4_INNER",
        |root| {
            let (r, _src) = rig_with_backups(root, true);
            smoke_named(root, "m6-forms-vorlagen-save-off", "wide", "en", &[]);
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

fn smoke_backup_shot(
    root: &Path,
    scene: &str,
    layout: &str,
    lang: &str,
    shot: &str,
    backup: &Backup,
) {
    run_smoke(
        root,
        scene,
        layout,
        lang,
        &format!("target/smoke-artifacts/{shot}-{layout}-{lang}.png"),
        &[("KESTIC_SMOKE_BACKUP_ID", backup.id.as_str())],
    );
}

/// Issue #384 (M6-S64): non-blocking hourly-retention hint on `BackupRetentionPage`.
#[test]
fn m6_s64_retention_hourly_hint() {
    run_isolated_test(
        "m6_s64_retention_hourly_hint",
        "KESTIC_M6_64_RETENTION_INNER",
        |root| {
            let _fakes = StdFakes::start_with(FakeSetup::default());
            let rig = start_gui_rig(root);
            let (dest, _) = add_local_destination(
                &rig.daemon.client,
                &rig.variant.bin,
                &root.join("repo"),
                "Disk",
                |_| {},
            );
            let backup = add_folder_backup(
                &rig.daemon.client,
                &root.join("Documents"),
                &dest.id,
                "Documents",
                |_| {},
            );
            for (layout, lang) in [
                ("wide", "de"),
                ("wide", "en"),
                ("narrow", "de"),
                ("narrow", "en"),
            ] {
                smoke_backup_shot(
                    root,
                    "m6-s64-retention-hourly-hint",
                    layout,
                    lang,
                    "m6-s64-retention-hint",
                    &backup,
                );
            }
            let hourly_backup = add_folder_backup(
                &rig.daemon.client,
                &root.join("HourlyDocs"),
                &dest.id,
                "HourlyDocs",
                |b| {
                    b.schedule = Schedule::EveryNHours { interval_hours: 1 };
                    b.retention = RetentionPolicy {
                        keep_hourly: Some(KeepCount::Count(24)),
                        ..RetentionPolicy::standard()
                    };
                },
            );
            smoke_backup_shot(
                root,
                "m6-s64-retention-hourly-ok",
                "wide",
                "en",
                "m6-s64-retention-hourly-ok",
                &hourly_backup,
            );
            rig.daemon.stop();
        },
    );
}

/// Issue #384 (M6-S64): non-blocking hourly-retention hint on `BackupScheduleEditPage`.
#[test]
fn m6_s64_schedule_hourly_hint() {
    run_isolated_test(
        "m6_s64_schedule_hourly_hint",
        "KESTIC_M6_64_SCHEDULE_INNER",
        |root| {
            let _fakes = StdFakes::start_with(FakeSetup::default());
            let rig = start_gui_rig(root);
            let (dest, _) = add_local_destination(
                &rig.daemon.client,
                &rig.variant.bin,
                &root.join("repo"),
                "Disk",
                |_| {},
            );
            let backup = add_folder_backup(
                &rig.daemon.client,
                &root.join("Documents"),
                &dest.id,
                "Documents",
                |b| {
                    b.schedule = Schedule::EveryNHours { interval_hours: 1 };
                    b.retention = RetentionPolicy {
                        keep_hourly: Some(KeepCount::Count(24)),
                        ..RetentionPolicy::standard()
                    };
                },
            );
            for (layout, lang) in [
                ("wide", "de"),
                ("wide", "en"),
                ("narrow", "de"),
                ("narrow", "en"),
            ] {
                smoke_backup_shot(
                    root,
                    "m6-s64-schedule-hourly-hint",
                    layout,
                    lang,
                    "m6-s64-schedule-hint",
                    &backup,
                );
            }
            let standard_backup = add_folder_backup(
                &rig.daemon.client,
                &root.join("StandardDocs"),
                &dest.id,
                "StandardDocs",
                |_| {},
            );
            smoke_backup_shot(
                root,
                "m6-s64-schedule-non-hourly-retention",
                "wide",
                "en",
                "m6-s64-schedule-non-hourly-retention",
                &standard_backup,
            );
            rig.daemon.stop();
        },
    );
}

/// Issue #556: direct «View last run» action on `BackupDetailPage`.
#[test]
fn m8_s556_view_last_run_smoke() {
    run_isolated_test(
        "m8_s556_view_last_run_smoke",
        "KESTIC_M8_556_GUI_INNER",
        |root| {
            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                let sub_root = root.join(format!("{layout}-{lang}"));
                fs::create_dir_all(&sub_root).unwrap();
                let smoke_rig =
                    GuiSmokeRig::start_with(&sub_root, datetime!(2026-12-13 10:00:00 UTC), |o| {
                        o.enable_scheduler = false;
                    });
                let rig = smoke_rig.rig;
                let alpha = rig.add_backup("Alpha", |_| {});
                let never = rig.add_backup("NeverRun", |_| {});
                let client = &rig.daemon.client;
                fs::write(alpha.src_dir.join("alpha.txt"), b"ALPHA").unwrap();
                let alpha_run_id = client
                    .start_backup(&alpha.backup_id_str)
                    .expect("StartBackup");
                wait_for_state(client, Duration::from_secs(30), "backup ok", |s| {
                    s.recent_runs
                        .iter()
                        .find(|r| r.id().as_str() == alpha_run_id)
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                });
                rig.wrapper.hold("backup");
                let active_run_id = client
                    .start_backup(&alpha.backup_id_str)
                    .expect("StartBackup active");
                wait_for_state(client, Duration::from_secs(30), "backup active", |s| {
                    s.backups.iter().any(|b| {
                        b.backup.id.as_str() == alpha.backup_id_str
                            && b.active_run
                                .as_ref()
                                .is_some_and(|r| r.id().as_str() == active_run_id)
                    })
                });
                let hold_marker = format!("{}.backup", rig.wrapper.hold.display());
                let scene = "m8-s556-view-last-run";
                run_smoke(
                    &sub_root,
                    scene,
                    layout,
                    lang,
                    &format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png"),
                    &[
                        ("KESTIC_SMOKE_ALPHA_ID", alpha.backup_id_str.as_str()),
                        ("KESTIC_SMOKE_ALPHA_RUN_ID", alpha_run_id.as_str()),
                        ("KESTIC_SMOKE_ACTIVE_RUN_ID", active_run_id.as_str()),
                        ("KESTIC_SMOKE_NEVER_ID", never.backup_id_str.as_str()),
                        ("KESTIC_SMOKE_HOLD_MARKER", hold_marker.as_str()),
                    ],
                );
                rig.wrapper.release("backup");
                rig.daemon.stop();
            }
        },
    );
}
