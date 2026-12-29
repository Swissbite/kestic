// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Adopt-backups page, connect summary, found-backup cards, and unlock busy-state GUI smoke tests.

use crate::common;
use common::daemon_rig::DaemonRig;
use common::fakes::StdFakes;
use common::fixtures::{LocalBackupFixture, add_local_destination, write_incompressible_dataset};
use common::isolation::latest_variant;
use common::restic_spy::{hold_repo_lock, restic_repo_cmd};
use common::run_isolated_test;
use common::state_wait::{backup_summary, dest_summary, wait_for_state};
use kestic_core::meta_snapshot::{MetaDocument, MetaKeys};
use kestic_core::model::{
    Backup, BackupId, DestinationId, MaintenanceEntrySchedule, RunKind, RunStatus, Source,
};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::config::load_config;
use kestic_test_support::delayed_daemon::DelayedDaemon;
use kestic_test_support::repo_template::copy_template_repo;
use kestic_test_support::tools::find_lock_file;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use time::macros::datetime;

const HOLD_CAP: Duration = Duration::from_secs(30);

/// Backup IDs no daemon of this test generates by chance.
const RECENT: &str = "xxxx3333";
const OLD: &str = "xxxx4444";
const OWN: &str = "xxxx5555";
const UNREADABLE: &str = "xxxx6666";
const ORPHANED: &str = "xxxx7777";

fn smoke(root: &Path, scene: &str, (layout, lang): (&str, &str), env: &[(&str, &str)]) {
    smoke_named(
        root,
        scene,
        (layout, lang),
        &format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png"),
        env,
    );
}

fn smoke_named(
    root: &Path,
    scene: &str,
    (layout, lang): (&str, &str),
    screenshot_rel: &str,
    env: &[(&str, &str)],
) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_with_env(scene, layout, lang, screenshot_rel, &[], env);
}

/// Writes snapshots into the repository the way computer `host` would; `None` is this computer.
struct Alt {
    bin: PathBuf,
    repo: PathBuf,
    password: String,
    cache: PathBuf,
    host: Option<&'static str>,
}

impl Alt {
    fn cmd(&self) -> Command {
        let mut cmd = restic_repo_cmd(&self.bin, &self.repo, &self.password, &self.cache);
        if let Some(host) = self.host {
            cmd.args(["--host", host]);
        }
        cmd
    }

    /// A snapshot of `dir` for `backup` at local time `when` (`YYYY-MM-DD hh:mm:ss`).
    fn backup(&self, backup: &Backup, dir: &Path, when: &str) {
        let out = self
            .cmd()
            .args(["backup", "--json", "--time", when, "--tag", &backup.tag()])
            .arg(dir)
            .output()
            .expect("spawn restic");
        assert!(
            out.status.success(),
            "restic backup: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// The metadata document of `backup`, so that it can be taken over.
    fn write_meta(&self, backup: &Backup) {
        self.write_meta_bytes(
            backup,
            &MetaDocument::new(backup, MetaKeys::default()).to_bytes(),
        );
    }

    /// `bytes` as the metadata document of `backup`.
    fn write_meta_bytes(&self, backup: &Backup, bytes: &[u8]) {
        let mut child = self
            .cmd()
            .args(["backup", "--stdin", "--stdin-filename", "kestic-meta.json"])
            .args(["--tag", &backup.meta_tag()])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .expect("spawn restic");
        child
            .stdin
            .take()
            .expect("stdin")
            .write_all(bytes)
            .expect("write document");
        assert!(child.wait().expect("restic").success(), "metadata written");
    }
}

/// AC-M6-05-3 (a), (b), AC-M6-05-4, AC-M6-05-10 (a), (b): the page lists the backup of «alt»
/// from 3 days ago with host, time and warning and the one from 8 days ago without a warning; the
/// confirmation names the number of snapshots; Escape and Cancel close it and (b) the daemon has
/// no new backup and no adoption run afterwards.
#[test]
fn ac_m6_05_3_4_10_adopt_page() {
    run_isolated_test(
        "ac_m6_05_3_4_10_adopt_page",
        "KESTIC_M6_05_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 09:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let fx = rig.add_backup("Fotos", |_| {});
            let client = &rig.daemon.client;
            let alt = Alt {
                bin: rig.variant.bin.clone(),
                repo: fx.repo_dir.clone(),
                password: fx.password.clone(),
                cache: root.join("alt-cache"),
                host: Some("alt"),
            };
            let this = Alt {
                bin: rig.variant.bin.clone(),
                repo: fx.repo_dir.clone(),
                password: fx.password.clone(),
                cache: root.join("this-cache"),
                host: None,
            };
            let foreign = |id: &str, name: &str| {
                Backup::with_id(
                    BackupId::parse(id).expect("id"),
                    name,
                    Source::folder(PathBuf::from(format!("/home/owner/{name}"))),
                    fx.dest.id.clone(),
                )
                .expect("backup")
            };
            let recent = foreign(RECENT, "Dokumente");
            let old = foreign(OLD, "Musik");
            // Hours away from a whole day, so the time zone of `--time` changes no day count.
            alt.backup(&recent, &fx.src_dir, "2026-11-27 21:00:00");
            alt.backup(&recent, &fx.src_dir, "2026-11-28 03:00:00");
            alt.backup(&old, &fx.src_dir, "2026-11-23 03:00:00");
            alt.write_meta(&recent);
            alt.write_meta(&old);
            let own = foreign(OWN, "Projekte");
            this.backup(&own, &fx.src_dir, "2026-11-28 03:00:00");
            this.write_meta(&own);
            let unreadable = foreign(UNREADABLE, "Kaputt");
            alt.backup(&unreadable, &fx.src_dir, "2026-11-20 03:00:00");
            alt.write_meta_bytes(&unreadable, b"not a description");
            alt.backup(
                &foreign(ORPHANED, "Verwaist"),
                &fx.src_dir,
                "2026-11-20 03:00:00",
            );

            let listed = client
                .list_adoptable_backups(fx.dest.id.as_str())
                .expect("ListAdoptableBackups");
            let count = |id: &str| {
                listed
                    .backups
                    .iter()
                    .find(|b| b.backup_id == id)
                    .map(|b| b.snapshot_count)
            };
            assert_eq!(count(RECENT), Some(2), "two snapshots of the young backup");
            assert_eq!(count(OLD), Some(1), "one snapshot of the old backup");
            assert!(
                listed
                    .backups
                    .iter()
                    .any(|b| b.backup_id == UNREADABLE && b.unreadable.is_some()),
                "the broken description is unreadable: {listed:?}"
            );
            let before = client.get_state().expect("GetState");

            for layout_lang in [("wide", "en"), ("narrow", "de")] {
                smoke(
                    root,
                    "m6-forms-adopt-page",
                    layout_lang,
                    &[
                        ("KESTIC_SMOKE_ADOPT_RECENT", RECENT),
                        ("KESTIC_SMOKE_ADOPT_OLD", OLD),
                        ("KESTIC_SMOKE_ADOPT_SNAPSHOTS", "3"),
                        ("KESTIC_SMOKE_ADOPT_OWN", OWN),
                        ("KESTIC_SMOKE_ADOPT_UNREADABLE", UNREADABLE),
                    ],
                );
            }

            let after = client.get_state().expect("GetState");
            assert_eq!(
                after.backups.len(),
                before.backups.len(),
                "AC-M6-05-10 (b) no backup taken over"
            );
            let adoptions = |state: &kestic_daemon::dbus_api::DaemonStateDto| {
                state
                    .recent_runs
                    .iter()
                    .filter(|r| matches!(r.kind(), RunKind::Meta { backup_id: None }))
                    .count()
            };
            assert_eq!(
                adoptions(&after),
                adoptions(&before),
                "AC-M6-05-10 (b) no adoption run"
            );
            rig.daemon.stop();
        },
    );
}

/// AC-M6-05-7 (a), (b), (c): «Add Destination» connects a repository that holds two Kestic
/// backups of computer `<b>alt</b>` (three snapshots) and one snapshot without a Kestic tag; the
/// step «Summary» shows the repository ID, 4 snapshots, the backups of that computer, the
/// snapshot without a tag, the sentence that Kestic never removes it and «Manual only»
/// maintenance, which (c) is what the daemon saved.
#[test]
fn ac_m6_05_7_connect_summary_step() {
    run_isolated_test(
        "ac_m6_05_7_connect_summary_step",
        "KESTIC_M6_05_7_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 09:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let host = "<b>alt</b>";
            let src = root.join("summary-src");
            std::fs::create_dir_all(&src).expect("source folder");
            std::fs::write(src.join("a.txt"), "a").expect("source file");
            let other_dest = DestinationId::generate().expect("destination ID");
            let foreign = |id: &str, name: &str| {
                Backup::with_id(
                    BackupId::parse(id).expect("id"),
                    name,
                    Source::folder(PathBuf::from(format!("/home/owner/{name}"))),
                    other_dest.clone(),
                )
                .expect("backup")
            };
            for (index, layout_lang) in [("wide", "en"), ("narrow", "de")].into_iter().enumerate() {
                let repo = copy_template_repo(
                    &rig.variant.bin,
                    &root.join(format!("summary-repo-{index}")),
                );
                let alt = Alt {
                    bin: rig.variant.bin.clone(),
                    repo: repo.path.clone(),
                    password: repo.password.clone(),
                    cache: root.join("alt-cache"),
                    host: Some(host),
                };
                let recent = foreign(RECENT, "Dokumente");
                alt.backup(&recent, &src, "2026-11-27 21:00:00");
                alt.backup(&recent, &src, "2026-11-28 03:00:00");
                alt.backup(&foreign(OLD, "Musik"), &src, "2026-11-23 03:00:00");
                let out = alt
                    .cmd()
                    .args(["backup", "--json"])
                    .arg(&src)
                    .output()
                    .expect("spawn restic");
                assert!(out.status.success(), "snapshot without a tag");
                let name = format!("Geteilt {index}");
                smoke(
                    root,
                    "m6-kit-connect-summary",
                    layout_lang,
                    &[
                        ("KESTIC_SMOKE_DEST_NAME", name.as_str()),
                        ("KESTIC_SMOKE_FOLDER", &repo.path.to_string_lossy()),
                        ("KESTIC_SMOKE_REPO_PASSWORD", repo.password.as_str()),
                        ("KESTIC_SMOKE_SUMMARY_REPO", &repo.repo_id[..8]),
                        ("KESTIC_SMOKE_SUMMARY_HOST", host),
                    ],
                );
                let config = load_config(&rig.daemon.config_path).expect("config");
                let saved = config
                    .destinations
                    .iter()
                    .find(|d| d.name == name)
                    .expect("the destination is saved");
                assert_eq!(
                    saved.maintenance.prune,
                    MaintenanceEntrySchedule::ManualOnly,
                    "(c) prune of {name}"
                );
                assert_eq!(
                    saved.maintenance.check,
                    MaintenanceEntrySchedule::ManualOnly,
                    "(c) check of {name}"
                );
            }
            rig.daemon.stop();
        },
    );
}

/// AC-M6-05-8 (a), (b), AC-M6-05-9 (b), (c): an instance without backups has the destinations
/// «Leer», without backups of other computers, and «NAS», with the backup «Dokumente» of
/// computer «alt» (two snapshots and its description), a second backup of «alt» whose
/// description cannot be read and one snapshot without a Kestic tag. While only «Leer» exists, the overview
/// stays at the welcome view; then it shows «Backups found on ‘NAS’», the restore area lists both
/// backups of «alt» on top, and «Take Backups Over…» opens the page of «NAS».
#[test]
fn ac_m6_05_8_9_found_backups() {
    run_isolated_test(
        "ac_m6_05_8_9_found_backups",
        "KESTIC_M6_05_8_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 09:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            rig.add_destination("Leer", |_| {});
            smoke(root, "m6-kit-found-none", ("wide", "en"), &[]);

            let repo = root.join("repo-NAS");
            let (nas, password) =
                add_local_destination(&rig.daemon.client, &rig.variant.bin, &repo, "NAS", |_| {});
            let alt = Alt {
                bin: rig.variant.bin.clone(),
                repo,
                password,
                cache: root.join("alt-cache"),
                host: Some("alt"),
            };
            let src = root.join("found-src");
            std::fs::create_dir_all(&src).expect("source folder");
            std::fs::write(src.join("a.txt"), "a").expect("source file");
            let foreign = |id: &str, name: &str| {
                Backup::with_id(
                    BackupId::parse(id).expect("id"),
                    name,
                    Source::folder(PathBuf::from(format!("/home/owner/{name}"))),
                    nas.id.clone(),
                )
                .expect("backup")
            };
            let named = foreign(RECENT, "Dokumente");
            alt.backup(&named, &src, "2026-11-27 21:00:00");
            alt.backup(&named, &src, "2026-11-28 03:00:00");
            alt.write_meta(&named);
            let unreadable = foreign(OLD, "Musik");
            alt.backup(&unreadable, &src, "2026-11-23 03:00:00");
            alt.write_meta_bytes(&unreadable, b"not a description");
            let out = alt
                .cmd()
                .args(["backup", "--json"])
                .arg(&src)
                .output()
                .expect("spawn restic");
            assert!(out.status.success(), "snapshot without a tag");

            for layout_lang in [("wide", "en"), ("narrow", "de")] {
                smoke(
                    root,
                    "m6-kit-found-backups",
                    layout_lang,
                    &[
                        ("KESTIC_SMOKE_FOUND_DEST", nas.id.as_str()),
                        ("KESTIC_SMOKE_FOUND_NAMED", RECENT),
                        ("KESTIC_SMOKE_FOUND_UNNAMED", OLD),
                    ],
                );
            }
            rig.daemon.stop();
        },
    );
}

/// Seeds `count` foreign backups on `dest_id` from host `"alt"` and returns their IDs sorted
/// ascending (matching the list order of `AdoptBackupsPage`).
fn seed_adoptable_backups(
    alt: &Alt,
    dest_id: &DestinationId,
    src: &Path,
    count: usize,
) -> Vec<String> {
    let mut ids: Vec<String> = (0..count)
        .map(|_| BackupId::generate().expect("id").as_str().to_string())
        .collect();
    ids.sort();
    for (i, id) in ids.iter().enumerate() {
        let is_recent = i % 2 == 0;
        let label = if is_recent {
            format!("Dokumente {i}")
        } else {
            format!("Musik {i}")
        };
        let when = if is_recent {
            "2026-11-28 03:00:00"
        } else {
            "2026-11-23 03:00:00"
        };
        let b = Backup::with_id(
            BackupId::parse(id).expect("id"),
            &label,
            Source::folder(PathBuf::from(format!("/home/owner/{label}"))),
            dest_id.clone(),
        )
        .expect("backup");
        alt.backup(&b, src, when);
        alt.write_meta(&b);
    }
    ids
}

/// Issue #479: while `AdoptBackupsPage` waits on `AdoptBackups`, `adoptWaitingMessage` shows a
/// running `BusyIndicator` (`smallMedium`, `Accessible.name` = status text) alongside
/// «Taking backups over…» / «Backups werden übernommen…», disables the list and selection
/// controls, keeps Tab and Escape handling clean, suppresses stale list replies and the empty
/// placeholder while waiting, and disappears once adoption completes or fails.
#[test]
fn adopt_page_busy_indicator() {
    run_isolated_test(
        "adopt_page_busy_indicator",
        "KESTIC_M6_05_BUSY_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let back = format!("{KESTIC_BUS_NAME}.Real");
            let rig = DaemonRig::start_on(
                root,
                &latest_variant(),
                "",
                &back,
                datetime!(2026-12-01 09:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let hold_file = root.join("adopt-hold-gate");
            let hold_str = hold_file.to_string_lossy().into_owned();
            let list_hold_file = root.join("adopt-list-hold-gate");
            let list_hold_str = list_hold_file.to_string_lossy().into_owned();
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let _stand_in =
                DelayedDaemon::start_gated(&dbus_addr, KESTIC_BUS_NAME, &back, move |member, _| {
                    if member == "AdoptBackups" {
                        DelayedDaemon::hold_until_removed(&hold_file, HOLD_CAP);
                    } else if member == "ListAdoptableBackups" {
                        DelayedDaemon::hold_until_removed(&list_hold_file, HOLD_CAP);
                    }
                });
            let src = root.join("adopt-busy-src");
            std::fs::create_dir_all(&src).expect("source folder");
            std::fs::write(src.join("a.txt"), "a").expect("source file");

            let repo = root.join("adopt-busy-repo");
            let (dest, password) =
                add_local_destination(&rig.daemon.client, &rig.variant.bin, &repo, "Adopt", |_| {});
            let alt = Alt {
                bin: rig.variant.bin.clone(),
                repo,
                password,
                cache: root.join("alt-cache"),
                host: Some("alt"),
            };
            // Seed 8 backups sorted by ID so both wide/en (8 rows) and narrow/de (6 remaining)
            // overflow the viewport and adopt the bottom two rows of the list.
            let ids = seed_adoptable_backups(&alt, &dest.id, &src, 8);

            let mut adopted_so_far = 0usize;
            for (index, layout_lang) in [("wide", "en"), ("narrow", "de")].into_iter().enumerate() {
                let top = ids.len() - index * 2;
                smoke(
                    root,
                    "m6-forms-adopt-waiting",
                    layout_lang,
                    &[
                        ("KESTIC_SMOKE_DEST_ID", dest.id.as_str()),
                        ("KESTIC_SMOKE_ADOPT_FIRST", ids[0].as_str()),
                        ("KESTIC_SMOKE_ADOPT_OLD", ids[top - 1].as_str()),
                        ("KESTIC_SMOKE_ADOPT_RECENT", ids[top - 2].as_str()),
                        ("KESTIC_SMOKE_HOLD_FILE", hold_str.as_str()),
                    ],
                );
                adopted_so_far += 2;
                let state = rig.daemon.client.get_state().expect("GetState");
                let adopted_count = state
                    .backups
                    .iter()
                    .filter(|b| b.backup.destination_id == dest.id)
                    .count();
                assert_eq!(
                    adopted_count, adopted_so_far,
                    "adopted backups count after {layout_lang:?}"
                );
                let remaining = rig
                    .daemon
                    .client
                    .list_adoptable_backups(dest.id.as_str())
                    .expect("ListAdoptableBackups");
                assert_eq!(
                    remaining.backups.len(),
                    ids.len() - adopted_so_far,
                    "remaining adoptable backups after {layout_lang:?}: {remaining:?}"
                );
            }

            let empty_repo = root.join("adopt-empty-repo");
            let (empty_dest, _) = add_local_destination(
                &rig.daemon.client,
                &rig.variant.bin,
                &empty_repo,
                "EmptyAdopt",
                |_| {},
            );
            smoke(
                root,
                "m6-forms-adopt-empty-waiting",
                ("wide", "en"),
                &[
                    ("KESTIC_SMOKE_DEST_ID", empty_dest.id.as_str()),
                    ("KESTIC_SMOKE_HOLD_FILE", hold_str.as_str()),
                    ("KESTIC_SMOKE_LIST_HOLD_FILE", list_hold_str.as_str()),
                ],
            );
            rig.daemon.stop();
        },
    );
}

/// Runs a manual backup on `fx` and waits for it to finish `Ok`, so packfiles exist in
/// `fx.repo_dir` for `restic check --read-data` to hold an exclusive lock reliably.
fn initial_backup_ok(rig: &DaemonRig, fx: &LocalBackupFixture) {
    rig.daemon
        .client
        .start_backup(&fx.backup_id_str)
        .expect("initial manual backup");
    wait_for_state(
        &rig.daemon.client,
        Duration::from_secs(30),
        "initial backup Ok",
        |s| {
            let b = backup_summary(s, &fx.backup.id);
            b.active_run.is_none()
                && b.last_run
                    .as_ref()
                    .is_some_and(|r| r.status() == RunStatus::Ok)
        },
    );
}

/// Seeds a real stale exclusive lock on `fx.repo_dir` via a SIGKILLed `restic check --read-data`
/// and triggers a manual backup so the daemon detects `has_stale_lock == true`.
fn seed_stale_lock(root: &Path, rig: &DaemonRig, fx: &LocalBackupFixture) {
    let mut cmd = restic_repo_cmd(
        &rig.variant.bin,
        &fx.repo_dir,
        &fx.password,
        &root.join("restic-cache"),
    );
    cmd.args(["check", "--read-data"]);
    let mut killed = hold_repo_lock(cmd, &fx.repo_dir);
    killed.kill().expect("SIGKILL check");
    killed.wait().expect("reap check");
    assert!(
        find_lock_file(&fx.repo_dir.join("locks")).is_some(),
        "stale exclusive lock remains on disk"
    );
    rig.daemon
        .client
        .start_backup(&fx.backup_id_str)
        .expect("start backup against stale lock");
    wait_for_state(
        &rig.daemon.client,
        Duration::from_secs(30),
        "stale lock detected",
        |s| dest_summary(s, &fx.dest.id).has_stale_lock,
    );
}

/// Issue #493 (1): on `DestinationDetailPage`, clicking «Unlock…» (`destUnlockAction`) shows a
/// running `BusyIndicator` (`smallMedium`, `Accessible.name` = status text) alongside
/// «Removing lock…» / «Sperre wird entfernt…», disables `destUnlockAction` and colliding actions
/// while `UnlockDestination` is held, clears on both error and success, and cleans up on Escape.
#[test]
fn destination_detail_unlock_busy_state() {
    run_isolated_test(
        "destination_detail_unlock_busy_state",
        "KESTIC_M6_493_UNLOCK_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let back = format!("{KESTIC_BUS_NAME}.Real");
            let rig = DaemonRig::start_on(
                root,
                &latest_variant(),
                "",
                &back,
                datetime!(2026-12-01 09:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let hold_file = root.join("unlock-hold-gate");
            let hold_str = hold_file.to_string_lossy().into_owned();
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let _stand_in =
                DelayedDaemon::start_gated(&dbus_addr, KESTIC_BUS_NAME, &back, move |member, _| {
                    if member == "UnlockDestination" {
                        DelayedDaemon::hold_until_removed(&hold_file, HOLD_CAP);
                    }
                });

            let fx = rig.add_backup("Docs", |_| {});
            write_incompressible_dataset(&fx.src_dir, 16, 1024 * 1024);
            initial_backup_ok(&rig, &fx);
            let other_repo = root.join("other-idle-repo");
            let (other_dest, _) = add_local_destination(
                &rig.daemon.client,
                &rig.variant.bin,
                &other_repo,
                "Other Idle",
                |_| {},
            );
            let repo_cfg = fx.repo_dir.join("config");
            let repo_cfg_str = repo_cfg.to_string_lossy().into_owned();

            for layout_lang in [("wide", "en"), ("narrow", "de")] {
                seed_stale_lock(root, &rig, &fx);
                let mut env = vec![
                    ("KESTIC_SMOKE_DEST_ID", fx.dest.id.as_str()),
                    ("KESTIC_SMOKE_HOLD_FILE", hold_str.as_str()),
                ];
                if layout_lang.0 == "wide" {
                    env.push(("KESTIC_SMOKE_OTHER_DEST_ID", other_dest.id.as_str()));
                }
                smoke(root, "m6-forms-dest-unlock-busy", layout_lang, &env);
                assert!(
                    find_lock_file(&fx.repo_dir.join("locks")).is_none(),
                    "stale lock removed after unlock ({layout_lang:?})"
                );
                let state = rig.daemon.client.get_state().expect("GetState");
                assert!(
                    !dest_summary(&state, &fx.dest.id).has_stale_lock,
                    "has_stale_lock cleared after unlock ({layout_lang:?})"
                );
            }

            // Error recovery (UnlockDestination failure clears busy state and re-enables actions)
            // followed by leaving DestinationDetailPage via Escape in narrow mode while unlocking
            // (exercising Component.onDestruction -> forgetPendingCall cleanly while the daemon
            // still finishes removing the lock). Run with its own screenshot path so the four
            // clean busy-state screenshots above carry no leftover error toast.
            seed_stale_lock(root, &rig, &fx);
            smoke_named(
                root,
                "m6-forms-dest-unlock-busy",
                ("narrow", "en"),
                "target/smoke-artifacts/m6-forms-dest-unlock-busy-escape-narrow-en.png",
                &[
                    ("KESTIC_SMOKE_DEST_ID", fx.dest.id.as_str()),
                    ("KESTIC_SMOKE_HOLD_FILE", hold_str.as_str()),
                    ("KESTIC_SMOKE_REPO_CONFIG", repo_cfg_str.as_str()),
                    ("KESTIC_SMOKE_UNLOCK_ESCAPE", "1"),
                ],
            );
            wait_for_state(
                &rig.daemon.client,
                Duration::from_secs(30),
                "stale lock cleared after Escape",
                |s| !dest_summary(s, &fx.dest.id).has_stale_lock,
            );
            assert!(
                find_lock_file(&fx.repo_dir.join("locks")).is_none(),
                "stale lock removed on disk after Escape"
            );
            rig.daemon.stop();
        },
    );
}

/// Issue #493 (2): on `AdoptBackupsPage`, adopting one of two adoptable backups clears the stale
/// list immediately and shows `adoptLoadingIndicator` while `ListAdoptableBackups` reloads, then
/// displays only the remaining un-adopted backup without leaving/re-entering the page.
#[test]
fn adopt_page_reload_clears_stale_rows() {
    run_isolated_test(
        "adopt_page_reload_clears_stale_rows",
        "KESTIC_M6_493_ADOPT_RELOAD_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let back = format!("{KESTIC_BUS_NAME}.Real");
            let rig = DaemonRig::start_on(
                root,
                &latest_variant(),
                "",
                &back,
                datetime!(2026-12-01 09:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let hold_file = root.join("adopt-reload-hold-gate");
            let hold_str = hold_file.to_string_lossy().into_owned();
            let list_hold_file = root.join("adopt-reload-list-gate");
            let list_hold_str = list_hold_file.to_string_lossy().into_owned();
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let _stand_in =
                DelayedDaemon::start_gated(&dbus_addr, KESTIC_BUS_NAME, &back, move |member, _| {
                    if member == "AdoptBackups" {
                        DelayedDaemon::hold_until_removed(&hold_file, HOLD_CAP);
                    } else if member == "ListAdoptableBackups" {
                        DelayedDaemon::hold_until_removed(&list_hold_file, HOLD_CAP);
                    }
                });
            let src = root.join("adopt-reload-src");
            std::fs::create_dir_all(&src).expect("source folder");
            std::fs::write(src.join("a.txt"), "a").expect("source file");

            for (index, layout_lang) in [("wide", "en"), ("narrow", "de")].into_iter().enumerate() {
                let repo = root.join(format!("adopt-reload-repo-{index}"));
                let (dest, password) = add_local_destination(
                    &rig.daemon.client,
                    &rig.variant.bin,
                    &repo,
                    &format!("AdoptReload{index}"),
                    |_| {},
                );
                let alt = Alt {
                    bin: rig.variant.bin.clone(),
                    repo,
                    password,
                    cache: root.join("alt-cache"),
                    host: Some("alt"),
                };
                let ids = seed_adoptable_backups(&alt, &dest.id, &src, 2);
                let orphaned = Backup::with_id(
                    BackupId::parse(ORPHANED).expect("orphaned id"),
                    "Orphaned",
                    Source::folder(PathBuf::from("/home/owner/Orphaned")),
                    dest.id.clone(),
                )
                .expect("orphaned backup");
                alt.backup(&orphaned, &src, "2026-11-20 03:00:00");

                smoke(
                    root,
                    "m6-forms-adopt-reload",
                    layout_lang,
                    &[
                        ("KESTIC_SMOKE_DEST_ID", dest.id.as_str()),
                        ("KESTIC_SMOKE_ADOPT_FIRST", ids[0].as_str()),
                        ("KESTIC_SMOKE_ADOPT_SECOND", ids[1].as_str()),
                        ("KESTIC_SMOKE_HOLD_FILE", hold_str.as_str()),
                        ("KESTIC_SMOKE_LIST_HOLD_FILE", list_hold_str.as_str()),
                    ],
                );

                let state = rig.daemon.client.get_state().expect("GetState");
                let adopted: Vec<_> = state
                    .backups
                    .iter()
                    .filter(|b| b.backup.destination_id == dest.id)
                    .collect();
                assert_eq!(
                    adopted.len(),
                    1,
                    "exactly one backup adopted ({layout_lang:?})"
                );
                assert_eq!(
                    adopted[0]
                        .backup
                        .adopted_from
                        .as_ref()
                        .map(BackupId::as_str),
                    Some(ids[0].as_str()),
                    "adopted_from matches first backup ({layout_lang:?})"
                );
                let remaining = rig
                    .daemon
                    .client
                    .list_adoptable_backups(dest.id.as_str())
                    .expect("ListAdoptableBackups");
                assert_eq!(
                    remaining.backups.len(),
                    1,
                    "exactly one adoptable backup remains ({layout_lang:?})"
                );
                assert_eq!(
                    remaining.backups[0].backup_id, ids[1],
                    "remaining adoptable backup is the second one ({layout_lang:?})"
                );
            }
            rig.daemon.stop();
        },
    );
}

/// Issue #874 (`AC-M19-874-1`, `AC-M19-874-2`): choosing «Release Lock…» on `DestinationDetailPage`
/// opens a confirmation dialog naming the destination with «Cancel» focused; nothing is released
/// before confirming or when cancelled with Return/Escape, and confirming releases the lock once.
#[test]
fn release_lock_dialog_asks_and_cancels_or_confirms() {
    run_isolated_test(
        "release_lock_dialog_asks_and_cancels_or_confirms",
        "KESTIC_M19_874_RELEASE_LOCK_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let back = format!("{KESTIC_BUS_NAME}.Real");
            let rig = DaemonRig::start_on(
                root,
                &latest_variant(),
                "",
                &back,
                datetime!(2026-12-01 09:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let unlock_calls = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let unlock_calls_gate = std::sync::Arc::clone(&unlock_calls);
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let _stand_in =
                DelayedDaemon::start_gated(&dbus_addr, KESTIC_BUS_NAME, &back, move |member, _| {
                    if member == "UnlockDestination" {
                        unlock_calls_gate.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    }
                });

            let dest_name = "NAS < & >";
            let fx = rig.add_backup("Docs", |_| {});
            let mut dest_cfg = fx.dest.clone();
            dest_cfg.name = dest_name.to_owned();
            let state = rig.daemon.client.get_state().expect("GetState");
            let revision = dest_summary(&state, &fx.dest.id).revision.clone();
            rig.daemon
                .client
                .update_destination(
                    &dest_cfg,
                    "connect",
                    "",
                    &kestic_daemon::dbus_api::BackendSecrets::default(),
                    false,
                    &revision,
                )
                .expect("rename destination");
            write_incompressible_dataset(&fx.src_dir, 16, 1024 * 1024);
            initial_backup_ok(&rig, &fx);

            for layout_lang in [
                ("wide", "en"),
                ("narrow", "de"),
                ("narrow", "en"),
                ("wide", "de"),
            ] {
                unlock_calls.store(0, std::sync::atomic::Ordering::SeqCst);
                seed_stale_lock(root, &rig, &fx);
                smoke(
                    root,
                    "m6-forms-dest-release-lock-dialog",
                    layout_lang,
                    &[
                        ("KESTIC_SMOKE_DEST_ID", fx.dest.id.as_str()),
                        ("KESTIC_SMOKE_DEST_NAME", dest_name),
                    ],
                );
                assert_eq!(
                    unlock_calls.load(std::sync::atomic::Ordering::SeqCst),
                    1,
                    "AC-M19-874-2 (a): UnlockDestination called exactly once ({layout_lang:?})"
                );
                assert!(
                    find_lock_file(&fx.repo_dir.join("locks")).is_none(),
                    "stale lock removed on disk after confirm ({layout_lang:?})"
                );
                let state = rig.daemon.client.get_state().expect("GetState");
                assert!(
                    !dest_summary(&state, &fx.dest.id).has_stale_lock,
                    "has_stale_lock cleared after confirm ({layout_lang:?})"
                );
            }
            rig.daemon.stop();
        },
    );
}
