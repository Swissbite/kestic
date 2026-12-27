// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Accessibility (Tab chain, accessible names, announcements, Escape/focus), destructive-action
//! previews, column header/footer actions, form/dialog polish, and card/tray time parity tests.

use crate::common;
use common::daemon_rig::{DaemonRig, GuiSmokeRig as Rig};
use common::fakes::StdFakes;
use common::fixtures::add_local_destination;
use common::isolation::latest_variant;
use common::state_wait::{backup_summary, no_run_conditions, wait_for_state};
use common::{fetch_dbusmenu_items, run_isolated_test, wait_for_sni_service};
use kestic_core::model::{Backup, RunConditions, RunStatus};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::Duration;
use time::macros::datetime;

fn run_home_once(r: &DaemonRig, home: &Backup) {
    let before = backup_summary(&r.daemon.client.get_state().expect("state"), &home.id)
        .last_run
        .as_ref()
        .map(|run| run.id().clone());
    r.daemon
        .client
        .start_backup(home.id.as_str())
        .expect("start Home");
    wait_for_state(&r.daemon.client, Duration::from_secs(30), "Home ran", |s| {
        let summary = backup_summary(s, &home.id);
        summary.active_run.is_none()
            && summary.last_run.as_ref().is_some_and(|run| {
                run.status() == RunStatus::Ok && Some(run.id().clone()) != before
            })
    });
}

fn s09_smoke(root: &Path, scene: &str, layout: &str, lang: &str) {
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
        &[],
    );
}

/// AC-M6-09-1 (a), (b): Destructive MVP actions (overwrite restore, retention save with removals,
/// maintenance prune schedule) show preview/dry-run and clear consequence; cancelling changes nothing.
#[test]
fn ac_m6_09_1_destructive_actions_preview_and_cancel() {
    run_isolated_test(
        "ac_m6_09_1_destructive_actions_preview_and_cancel",
        "KESTIC_M6_09_1_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let dest = rig.add_destination("NAS", |_| {});
            let home = rig.add_backup_to(&dest, "Home", |b| {
                b.run_conditions = no_run_conditions();
            });
            let src = root.join("src-Home");
            fs::write(src.join("file-1.txt"), "original-content").expect("write file-1");
            run_home_once(&rig, &home);
            fs::write(src.join("file-2.txt"), "second-snapshot").expect("write file-2");
            run_home_once(&rig, &home);

            // Overwrite file-1.txt locally to verify cancelled overwrite restore leaves it intact.
            fs::write(src.join("file-1.txt"), "local-modified").expect("modify file-1");

            let before_state = rig.daemon.client.get_state().expect("state before");
            let before_retention = before_state
                .backups
                .iter()
                .find(|b| b.backup.id == home.id)
                .expect("Home")
                .backup
                .retention
                .clone();
            let before_maint = before_state
                .destinations
                .iter()
                .find(|d| d.destination.id == dest.id)
                .expect("NAS")
                .destination
                .maintenance
                .clone();

            for lang in ["en", "de"] {
                s09_smoke(root, "m6-s09-destructive", "wide", lang);
            }

            assert_eq!(
                fs::read_to_string(src.join("file-1.txt")).expect("read file-1"),
                "local-modified",
                "(b) cancelled overwrite restore must not modify target file"
            );
            let after_state = rig.daemon.client.get_state().expect("state after");
            let after_retention = after_state
                .backups
                .iter()
                .find(|b| b.backup.id == home.id)
                .expect("Home")
                .backup
                .retention
                .clone();
            let after_maint = after_state
                .destinations
                .iter()
                .find(|d| d.destination.id == dest.id)
                .expect("NAS")
                .destination
                .maintenance
                .clone();
            assert_eq!(
                after_retention, before_retention,
                "(b) cancelled retention dialog must not change retention"
            );
            assert_eq!(
                after_maint, before_maint,
                "(b) cancelled prune dialog must not change maintenance schedule"
            );

            rig.daemon.stop();
        },
    );
}

/// AC-M6-09-4 (a), (b), (c): Removing backup or destination from Kestic shows confirmation-only
/// dialog stating snapshots remain, cancelling keeps config, confirming removes only config.
#[test]
fn ac_m6_09_4_remove_from_kestic_keeps_repo_and_snapshots() {
    run_isolated_test(
        "ac_m6_09_4_remove_from_kestic_keeps_repo_and_snapshots",
        "KESTIC_M6_09_4_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let repo_dir = root.join("repo-NAS");
            let (dest, password) = add_local_destination(
                &rig.daemon.client,
                &latest_variant().bin,
                &repo_dir,
                "NAS",
                |_| {},
            );
            let home = rig.add_backup_to(&dest, "Home", |b| {
                b.run_conditions = no_run_conditions();
            });
            fs::write(root.join("src-Home").join("file-1.txt"), "keep-me").expect("write file-1");
            run_home_once(&rig, &home);

            s09_smoke(root, "m6-s09-remove-config", "wide", "en");

            let state = rig.daemon.client.get_state().expect("state after removal");
            assert!(
                state.backups.is_empty(),
                "(b) backup must be removed from Kestic config"
            );
            assert!(
                state.destinations.is_empty(),
                "(b) destination must be removed from Kestic config"
            );

            // Verify repo and snapshot on disk are untouched via restic snapshots.
            let pw_file = root.join("repo-pw.txt");
            fs::write(&pw_file, format!("{password}\n")).expect("write pw");
            let out = Command::new(&latest_variant().bin)
                .args([
                    "-r",
                    repo_dir.to_str().expect("utf8"),
                    "--password-file",
                    pw_file.to_str().expect("utf8"),
                    "snapshots",
                    "--json",
                ])
                .output()
                .expect("run restic snapshots");
            assert!(
                out.status.success(),
                "(b) restic repo must remain readable after removing destination from Kestic: {}",
                String::from_utf8_lossy(&out.stderr)
            );
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                stdout.contains("src-Home"),
                "(b) snapshot in repo must remain unchanged:\n{stdout}"
            );

            rig.daemon.stop();
        },
    );
}

/// AC-M6-09-2 (a), (b): Tab traverses every activatable control in visible order across every
/// MVP screen, and Enter/Space triggers controls.
#[test]
fn ac_m6_09_2_tab_chain_all_screens() {
    run_isolated_test(
        "ac_m6_09_2_tab_chain_all_screens",
        "KESTIC_M6_09_2_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let dest = rig.add_destination("NAS", |_| {});
            let home = rig.add_backup_to(&dest, "Home", |b| {
                b.run_conditions = no_run_conditions();
            });
            let src = root.join("src-Home");
            fs::write(src.join("file-1.txt"), "one").expect("write file-1");
            run_home_once(&rig, &home);
            fs::write(src.join("file-2.txt"), "two").expect("write file-2");
            run_home_once(&rig, &home);

            s09_smoke(root, "m6-s09-tab-chain", "wide", "en");
            rig.daemon.stop();
        },
    );
}

/// AC-M6-09-3 (a), (b): Every activatable control on every MVP screen has a non-empty
/// Accessible.name (including IconOnly buttons and ComboBoxes).
#[test]
fn ac_m6_09_3_accessible_names_all_screens() {
    run_isolated_test(
        "ac_m6_09_3_accessible_names_all_screens",
        "KESTIC_M6_09_3_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let rig = DaemonRig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            let dest = rig.add_destination("NAS", |_| {});
            let home = rig.add_backup_to(&dest, "Home", |b| {
                b.run_conditions = no_run_conditions();
            });
            let src = root.join("src-Home");
            fs::write(src.join("file-1.txt"), "one").expect("write file-1");
            run_home_once(&rig, &home);
            fs::write(src.join("file-2.txt"), "two").expect("write file-2");
            run_home_once(&rig, &home);

            for lang in ["en", "de"] {
                s09_smoke(root, "m6-s09-names", "wide", lang);
            }
            rig.daemon.stop();
        },
    );
}

fn s41_start(root: &Path) -> Rig {
    Rig::start(root)
}

/// The daemon with the destination «NAS» and the backups «Home» (seven files, run once, so that
/// History holds a run and «Restore» a snapshot) and «Photos».
fn s41_backups_rig(root: &Path) -> Rig {
    let r = s41_start(root);
    let dest = r.rig.add_destination("NAS", |_| {});
    let home = r.rig.add_backup_to(&dest, "Home", |b| {
        b.run_conditions = no_run_conditions();
    });
    let src = root.join("src-Home");
    for i in 1..=6 {
        fs::write(src.join(format!("file-{i}.txt")), "kestic").expect("write source file");
    }
    r.rig.add_backup_to(&dest, "Photos", |b| {
        b.run_conditions = no_run_conditions();
    });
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
    r
}

/// Adds «Gone» on «NAS», whose source folder is missing: it cannot run.
fn s41_add_gone(r: &Rig, root: &Path) {
    let nas = r
        .rig
        .daemon
        .client
        .get_state()
        .expect("state")
        .destinations
        .into_iter()
        .find(|d| d.destination.name == "NAS")
        .expect("NAS")
        .destination;
    r.rig.add_backup_to(&nas, "Gone", |b| {
        b.run_conditions = no_run_conditions();
    });
    fs::remove_dir_all(root.join("src-Gone")).expect("remove the source of «Gone»");
}

fn smoke_artifact(root: &Path, scene: &str, layout: &str, lang: &str) {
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
        &[],
    );
}

fn s41_smoke_ephemeral(root: &Path, scene: &str, layout: &str, lang: &str) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_ephemeral(scene, layout, lang, &[]);
}

const WIDE_EN_DE: &[(&str, &str)] = &[("wide", "en"), ("wide", "de")];

/// Consolidated M6-S41 page-level screen-reader checks on one shared `backups_rig`:
/// - AC-M6-41-1 (a), (b): accessible name contains visible text; rows/buttons describe effect.
/// - AC-M6-41-6 (a): cards, options, chips and list rows expose choice as state.
/// - AC-M6-41-8 (a), (b): unique accessible names per screen; filter fields named for target.
/// - AC-M7-702-1 (a)–(c): every `ProgressBar` sets `Accessible.role: Accessible.ProgressBar` and
///   a non-empty descriptive `Accessible.name` (percent when determinate, phase/label when
///   indeterminate).
#[test]
fn ac_m6_41_1_6_8_names_choices_and_unique() {
    run_isolated_test(
        "ac_m6_41_1_6_8_names_choices_and_unique",
        "KESTIC_M6_41_1_INNER",
        |root| {
            let r = s41_backups_rig(root);
            // AC-M6-41-1 and AC-M6-41-8 (EN/DE) in one combined Qt flow.
            for (layout, lang) in WIDE_EN_DE {
                s41_smoke_ephemeral(root, "m6-a11y-pages-suite", layout, lang);
            }
            // AC-M6-41-6 (EN): choice exposed as state.
            s41_smoke_ephemeral(root, "m6-a11y-choices", "wide", "en");
            r.rig.daemon.stop();
        },
    );
}

/// Consolidated M6-S41 dialog, popup, restore keyboard and field-error checks on one shared
/// `backups_rig`:
/// - AC-M6-41-4 (a)–(d): dialog & assistant focus, «Cancel» default on destructive prompts,
///   focus return, and «Step n of m» progress naming.
/// - AC-M6-41-5 (a), (b): Escape closes only the topmost popup.
/// - AC-M6-41-7 (a)–(c): restore dialog keyboard navigation and focus ring (screenshots EN/DE).
/// - AC-M6-41-9 (a), (b): field error text as accessible description; Enter focuses first invalid.
#[test]
fn ac_m6_41_4_5_7_9_dialogs_escape_restore_and_errors() {
    run_isolated_test(
        "ac_m6_41_4_5_7_9_dialogs_escape_restore_and_errors",
        "KESTIC_M6_41_4_INNER",
        |root| {
            let r = s41_backups_rig(root);
            // AC-M6-41-5 (EN): Escape closes topmost popup.
            s41_smoke_ephemeral(root, "m6-a11y-escape", "wide", "en");
            // AC-M6-41-7 (EN/DE): restore dialog keyboard flow (keeps spec screenshots).
            for (layout, lang) in WIDE_EN_DE {
                smoke_artifact(root, "m6-a11y-restore", layout, lang);
            }
            s41_smoke_ephemeral(root, "m6-a11y-restore", "narrow", "de");
            // AC-M6-41-9 (EN/DE): field error descriptions and Enter focus movement.
            for (layout, lang) in WIDE_EN_DE {
                s41_smoke_ephemeral(root, "m6-a11y-field-errors", layout, lang);
            }
            // AC-M6-41-4 (EN/DE): add «Spare» (no backups, removable) and verify dialog focus.
            r.rig.add_destination("Spare", |_| {});
            for (layout, lang) in WIDE_EN_DE {
                s41_smoke_ephemeral(root, "m6-a11y-dialogs", layout, lang);
            }
            s41_smoke_ephemeral(root, "m6-a11y-dialogs", "narrow", "de");
            r.rig.daemon.stop();
        },
    );
}

/// Consolidated M6-S41 status exposure, default detail focus and live announcements on one shared
/// `backups_rig` grown step by step:
/// - AC-M6-41-2 (a)–(c): cards and rows expose status and date; tab emblem named «needs attention».
/// - AC-M6-41-3 (a): default focus on backup, destination and run details describes page status.
/// - AC-M6-41-10 (a), (b): start/end, failure and refused start are announced and shown on page.
#[test]
fn ac_m6_41_2_3_10_status_focus_and_announcements() {
    run_isolated_test(
        "ac_m6_41_2_3_10_status_focus_and_announcements",
        "KESTIC_M6_41_2_INNER",
        |root| {
            let r = s41_backups_rig(root);
            // AC-M6-41-2 (EN/DE): unreachable «Offline» gives the Destinations tab its emblem.
            r.rig.add_destination("Offline", |_| {});
            fs::remove_dir_all(root.join("repo-Offline")).expect("remove «Offline»");
            for (layout, lang) in WIDE_EN_DE {
                s41_smoke_ephemeral(root, "m6-a11y-rows", layout, lang);
            }
            // AC-M6-41-3 (EN/DE): add «Gone» (missing source) for disabled main-action focus.
            s41_add_gone(&r, root);
            for (layout, lang) in WIDE_EN_DE {
                s41_smoke_ephemeral(root, "m6-a11y-detail-focus", layout, lang);
            }
            // AC-M6-41-10 (EN/DE): add «Damaged»/«Broken» (missing keys) for failure announcement.
            let damaged = r.rig.add_destination("Damaged", |_| {});
            r.rig.add_backup_to(&damaged, "Broken", |b| {
                b.run_conditions = no_run_conditions();
            });
            let keys = root.join("repo-Damaged").join("keys");
            fs::remove_dir_all(&keys).expect("remove the keys of «Damaged»");
            fs::create_dir(&keys).expect("empty keys folder");
            for (layout, lang) in WIDE_EN_DE {
                s41_smoke_ephemeral(root, "m6-a11y-announce", layout, lang);
            }
            r.rig.daemon.stop();
        },
    );
}

fn s39_start(root: &Path) -> Rig {
    Rig::start(root)
}

/// The daemon with the destination «NAS» and the backups «Home» (seven files, run once, so that
/// History holds a run and «Restore» a snapshot), «Photos» and one with a name longer than the
/// breadcrumb row of the narrow window.
fn s39_backups_rig(root: &Path) -> Rig {
    let r = s39_start(root);
    let dest = r.rig.add_destination("NAS", |_| {});
    let s40d_no_conditions = RunConditions {
        require_ac_power: false,
        require_network: false,
        ..RunConditions::default()
    };
    let home = r.rig.add_backup_to(&dest, "Home", |b| {
        b.run_conditions = s40d_no_conditions.clone();
    });
    let src = root.join("src-Home");
    for i in 1..=6 {
        fs::write(src.join(format!("file-{i}.txt")), "kestic").expect("write source file");
    }
    r.rig.add_backup_to(&dest, "Photos", |b| {
        b.run_conditions = s40d_no_conditions.clone();
    });
    r.rig
        .add_backup_to(&dest, "Documents of the whole family archive", |b| {
            b.run_conditions = s40d_no_conditions;
        });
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
    r
}

fn s39_smoke(root: &Path, scene: &str, layout: &str, lang: &str) {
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
        &[],
    );
}

/// AC-M6-39-1: in the wide window, on Overview, Backups (list and detail), the detail with the
/// source editor beside it, Destinations, History, Restore (list and snapshots) and the
/// snapshots with a snapshot open, every page with visible actions shows (a) them in a header
/// bar at the top of its column, spanning the column, right-aligned, each with its text beside
/// the icon; (b) no column shows an action bar below it; (c) a page without visible actions
/// (the lists, the Overview without backups) shows no bar. English and German.
#[test]
fn ac_m6_39_1_actions_in_the_column_header() {
    run_isolated_test(
        "ac_m6_39_1_actions_in_the_column_header",
        "KESTIC_M6_39_1_INNER",
        |root| {
            let empty = s39_start(root);
            for lang in ["en", "de"] {
                s39_smoke(root, "m6-header-empty", "wide", lang);
            }
            empty.rig.daemon.stop();
            let r = s39_backups_rig(root);
            for lang in ["en", "de"] {
                s39_smoke(root, "m6-header-wide", "wide", lang);
            }
            r.rig.daemon.stop();
        },
    );
}

/// AC-M6-39-2: in the narrow window, on Overview, the detail of «Home», its snapshots and the
/// retention of the backup with the long name, (a) the actions of the page are in the footer at
/// the bottom of the page, above the tab bar, not in its header; (b) from the second level on ☰
/// sits at the right end of the breadcrumb row, in one row with the crumbs and inside the window
/// also beside a long name, with no row of its own; on the Overview, which has no breadcrumb, it
/// stands alone in the one row above the page. English and German.
#[test]
fn ac_m6_39_2_footer_and_menu_when_narrow() {
    run_isolated_test(
        "ac_m6_39_2_footer_and_menu_when_narrow",
        "KESTIC_M6_39_2_INNER",
        |root| {
            let r = s39_backups_rig(root);
            for lang in ["en", "de"] {
                s39_smoke(root, "m6-header-narrow", "narrow", lang);
            }
            r.rig.daemon.stop();
        },
    );
}

/// AC-M6-39-3: the detail of «Home» opened from the Overview shows (a) «Back Up Now» exactly
/// once in the window, as the page action, and (b) opens with the focus on it. Wide and narrow.
#[test]
fn ac_m6_39_3_back_up_now_once_and_default_focus() {
    run_isolated_test(
        "ac_m6_39_3_back_up_now_once_and_default_focus",
        "KESTIC_M6_39_3_INNER",
        |root| {
            let r = s39_backups_rig(root);
            for (layout, lang) in [("wide", "en"), ("wide", "de"), ("narrow", "en")] {
                s39_smoke(root, "m6-header-backup-now", layout, lang);
            }
            r.rig.daemon.stop();
        },
    );
}

/// AC-M6-39-4: in the narrow window, a snapshot of «Home» open in «Restore» with its files
/// selected (the selection bar shows): (a) the file list takes the whole height between the
/// header and the footer of its column and shows more than two whole rows. English and German.
#[test]
fn ac_m6_39_4_file_list_takes_the_free_height() {
    run_isolated_test(
        "ac_m6_39_4_file_list_takes_the_free_height",
        "KESTIC_M6_39_4_INNER",
        |root| {
            let r = s39_backups_rig(root);
            for lang in ["en", "de"] {
                s39_smoke(root, "m6-header-browse", "narrow", lang);
            }
            r.rig.daemon.stop();
        },
    );
}

fn s40a_start(root: &Path) -> Rig {
    Rig::start(root)
}

/// The destinations «NAS» and «Spare» (no backups, so it can be removed) and the backups «Home»
/// (run once, so that History holds a run) and «Photos» on «NAS».
fn rig_with_backups(root: &Path) -> Rig {
    let r = s40a_start(root);
    let dest = r.rig.add_destination("NAS", |_| {});
    let home = r.rig.add_backup_to(&dest, "Home", |b| {
        b.run_conditions = no_run_conditions();
    });
    let src = root.join("src-Home");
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
    r
}

fn s40a_smoke(root: &Path, scene: &str, layout: &str, lang: &str) {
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
        &[],
    );
}

/// Consolidated M6-S40a suite on one shared `rig_with_backups`:
/// - AC-M6-40-11 (a)–(d): dialog footer button roles, KDE vs macOS button order (locale-independent
///   geometry, checked in `wide/en`), and assistant footer order.
/// - AC-M6-40-12 (a), (b): «Configure Kestic» Notifications switches under «Notify on:» in a
///   two-column form (EN/DE).
/// - AC-M6-40-1 (a)–(d): restore dialog labels («Where to:», «Existing files:») and edit-page
///   form column alignment with full-width messages above forms (EN/DE).
#[test]
fn ac_m6_40_1_11_12_forms_dialogs_and_notifications() {
    run_isolated_test(
        "ac_m6_40_1_11_12_forms_dialogs_and_notifications",
        "KESTIC_M6_40_11_INNER",
        |root| {
            let r = rig_with_backups(root);
            // AC-M6-40-11: button-role geometry (KDE vs macOS) is locale-independent -> wide/en, plus narrow/de wrap check.
            s40a_smoke(root, "m6-a11y-dialog-order", "wide", "en");
            s40a_smoke(root, "m6-a11y-dialog-order", "narrow", "de");
            // AC-M6-40-12: notification switches (EN/DE).
            for (layout, lang) in WIDE_EN_DE {
                s40a_smoke(root, "m6-settings-notifications", layout, lang);
            }
            // AC-M6-40-1 (d): restore dialog labels (EN/DE).
            for (layout, lang) in WIDE_EN_DE {
                s40a_smoke(root, "m6-a11y-restore-form", layout, lang);
            }
            // AC-M6-40-1 (a)–(c): edit-page form layout (EN/DE).
            for (layout, lang) in WIDE_EN_DE {
                s40a_smoke(root, "m6-forms-edit-pages", layout, lang);
            }
            r.rig.daemon.stop();
        },
    );
}

struct Card {
    next: String,
    next_tooltip: String,
    status: String,
    status_tooltip: String,
}

/// Starts a daemon at 14:00 in Zurich with the backup «Home» (daily at 12:00) after one
/// successful run, shows the overview in `lang` and returns the card's texts and the tray's
/// line starting with `tray_prefix`.
fn card_and_tray(root: &Path, lang: &str, tray_prefix: &str) -> (Card, String) {
    common::fixtures::set_daemon_language(lang);
    let smoke_rig = common::daemon_rig::GuiSmokeRig::start_with(
        root,
        datetime!(2026-12-01 13:00:00 UTC),
        |o| {
            o.enable_scheduler = false;
        },
    );
    let fakes = &smoke_rig._fakes;
    let rig = &smoke_rig.rig;
    let dest = rig.add_destination("NAS", |_| {});
    let home = rig.add_backup_to(&dest, "Home", |b| b.run_conditions = no_run_conditions());
    rig.daemon
        .client
        .start_backup(home.id.as_str())
        .expect("start backup");
    wait_for_state(
        &rig.daemon.client,
        Duration::from_secs(30),
        "run end",
        |s| {
            let b = backup_summary(s, &home.id);
            b.active_run.is_none()
                && b.last_run
                    .as_ref()
                    .is_some_and(|run| run.status() == RunStatus::Ok)
        },
    );

    let sni_service = wait_for_sni_service(&fakes.sni_conn, Duration::from_secs(5));
    let mut tray = String::new();
    wait_until_within(
        Duration::from_secs(10),
        "the tray menu lists the next backup",
        || {
            tray = fetch_dbusmenu_items(&fakes.sni_conn, &sni_service)
                .into_iter()
                .map(|e| e.label)
                .find(|l| l.starts_with(tray_prefix))
                .unwrap_or_default();
            !tray.is_empty()
        },
    );

    let dump = root.join(format!("times-card-{lang}.txt"));
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_with_env(
        "m6-forms-times-card",
        "wide",
        lang,
        &format!("target/smoke-artifacts/m6-forms-times-card-wide-{lang}.png"),
        &[],
        &[
            ("KESTIC_SMOKE_TEXT_DUMP", dump.to_str().expect("utf-8 path")),
            ("TZ", "Europe/Zurich"),
        ],
    );
    smoke_rig.stop();
    let text = fs::read_to_string(&dump).expect("read the text dump");
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    assert_eq!(lines.len(), 4, "the card's texts: {lines:?}");
    let card = Card {
        next: lines[0].clone(),
        next_tooltip: lines[1].clone(),
        status: lines[2].clone(),
        status_tooltip: lines[3].clone(),
    };
    (card, tray)
}

/// AC-M6-40-7 (a), (b), English: (a) the card names the next backup «Next backup: tomorrow
/// 12:00», its tooltip and the status line's tooltip give the exact date in the locale's long
/// format; (b) the tray menu shows the same text.
#[test]
fn ac_m6_40_7_card_and_tray_en() {
    run_isolated_test(
        "ac_m6_40_7_card_and_tray_en",
        "KESTIC_M6_40_7_GUI_EN_INNER",
        |root| {
            let (card, tray) = card_and_tray(root, "en", "Next backup:");
            assert_eq!(card.next, "Next backup: tomorrow 12:00", "(a) card");
            assert_eq!(
                card.next_tooltip, "Wednesday, December 2, 2026 12:00",
                "(a) tooltip of the next backup"
            );
            assert!(
                card.status_tooltip
                    .starts_with("Tuesday, December 1, 2026 "),
                "(a) tooltip of the status line «{}»: {:?}",
                card.status,
                card.status_tooltip
            );
            assert_eq!(card.next, tray, "(b) card and tray");
        },
    );
}

/// AC-M6-40-7 (a), (b), German: (a) «Nächstes Backup: morgen 12:00» on the card, the tooltip in
/// the German long date format; (b) the same text in the tray.
#[test]
fn ac_m6_40_7_card_and_tray_de() {
    run_isolated_test(
        "ac_m6_40_7_card_and_tray_de",
        "KESTIC_M6_40_7_GUI_DE_INNER",
        |root| {
            let (card, tray) = card_and_tray(root, "de", "Nächstes Backup:");
            assert_eq!(card.next, "Nächstes Backup: morgen 12:00", "(a) card");
            assert_eq!(
                card.next_tooltip, "Mittwoch, 2. Dezember 2026 12:00",
                "(a) tooltip of the next backup"
            );
            assert_eq!(card.next, tray, "(b) card and tray");
        },
    );
}
