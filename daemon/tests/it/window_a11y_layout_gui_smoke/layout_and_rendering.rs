// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Highlighted rows, headings/messages, empty states, symbolic icons/emblems, multi-screen
//! narrow/breakpoint/wide layout-invariant sweep, cross-tab isolation, wrapped tooltips, and
//! Qt animation-driver race watchdog smoke tests.

use crate::common;
use common::daemon_rig::DaemonRig;
use common::fakes::StdFakes;
use common::fixtures::{RawSnapshot, add_local_destination, write_snapshot};
use common::isolation::latest_variant;
use common::rigs::GuiSmokeRig as Rig;
use common::state_wait::{backup_summary, no_run_conditions, wait_for_state};
use common::{find_kestic_binary, run_isolated_test};
use kestic_core::model::{Backup, Destination, RunStatus};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::delayed_daemon::DelayedDaemon;
use kestic_test_support::gui::{
    DARK_ICON_THEME_ENV, IsolatedEnv, QT_ANIMATION_DRIVER_RACE, SmokeContext, SmokeFixture,
    assert_smoke_png, remove_smoke_png, set_dark_theme,
};
use kestic_test_support::workspace::{files_with_ext, workspace_root};
use std::collections::BTreeSet;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, Instant};
use std::{fs, thread};
use time::macros::datetime;

fn s40b_start(root: &Path) -> Rig {
    Rig::start(root)
}

/// Starts `backup` and waits until its run ended with `status`; returns the run id.
fn s40b_run_to(r: &Rig, backup: &Backup, status: RunStatus) -> String {
    let client = &r.rig.daemon.client;
    client
        .start_backup(backup.id.as_str())
        .expect("start backup");
    let state = wait_for_state(client, Duration::from_secs(30), "run end", |s| {
        let b = backup_summary(s, &backup.id);
        b.active_run.is_none()
            && b.last_run
                .as_ref()
                .is_some_and(|run| run.status() == status)
    });
    backup_summary(&state, &backup.id)
        .last_run
        .as_ref()
        .expect("last run")
        .id()
        .as_str()
        .to_string()
}

/// The destination «NAS» with the backup «Home» (run once) and, written with the restic CLI, a
/// snapshot without a Kestic tag, so that the restore area lists a group of other snapshots.
fn rig_with_group(root: &Path) -> Rig {
    let r = s40b_start(root);
    let variant = latest_variant();
    let repo = root.join("repo-NAS");
    let (dest, password): (Destination, String) =
        add_local_destination(&r.rig.daemon.client, &variant.bin, &repo, "NAS", |_| {});
    let home = r
        .rig
        .add_backup_to(&dest, "Home", |b| b.run_conditions = no_run_conditions());
    s40b_run_to(&r, &home, RunStatus::Ok);
    let work = root.join("work-untagged");
    fs::create_dir_all(&work).expect("mkdir work");
    write_snapshot(
        &variant.bin,
        &repo,
        &password,
        &work,
        &RawSnapshot {
            tag: "",
            time: "2026-11-08 21:14:00",
            host: "notebook",
        },
    );
    r
}

/// The destination «NAS» with the backups «Home» (run once) and «Warn», whose run ended with a
/// warning about an unreadable file; returns the rig and the id of that run.
fn rig_with_warning(root: &Path) -> (Rig, String) {
    let r = s40b_start(root);
    let dest = r.rig.add_destination("NAS", |_| {});
    let home = r
        .rig
        .add_backup_to(&dest, "Home", |b| b.run_conditions = no_run_conditions());
    s40b_run_to(&r, &home, RunStatus::Ok);
    let warn = r
        .rig
        .add_backup_to(&dest, "Warn", |b| b.run_conditions = no_run_conditions());
    let bad = root.join("src-Warn").join("unreadable.secret");
    fs::write(&bad, b"cannot read me").expect("write unreadable file");
    fs::set_permissions(&bad, fs::Permissions::from_mode(0o000)).expect("chmod 000");
    let run = s40b_run_to(&r, &warn, RunStatus::Warning);
    fs::set_permissions(&bad, fs::Permissions::from_mode(0o644)).expect("chmod back");
    (r, run)
}

fn s40b_smoke(root: &Path, scene: &str, layout: &str, lang: &str, env: &[(&str, &str)]) {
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

const WIDE_EN_DE: &[(&str, &str)] = &[("wide", "en"), ("wide", "de")];

/// AC-M6-40-2: on a highlighted row of «Backups» and of the restore area (backup, group and
/// snapshot rows) (a) the chevron has the colour of highlighted text, (b) no backdrop lies behind
/// the icon, and (c) the title is bold. English and German.
#[test]
fn ac_m6_40_2_highlighted_rows() {
    run_isolated_test(
        "ac_m6_40_2_highlighted_rows",
        "KESTIC_M6_40_2_INNER",
        |root| {
            let r = rig_with_group(root);
            for (layout, lang) in WIDE_EN_DE {
                s40b_smoke(root, "m6-forms-rows", layout, lang, &[]);
            }
            r.rig.daemon.stop();
        },
    );
}

/// Consolidated M6-S40b suite on one shared `rig_with_warning`:
/// - AC-M6-40-3 (a), (c)–(e): section/sub-section headings, menu buttons with ▾, dialog/assistant
///   buttons ending with «…», navigation rows with chevron and no «…» (EN/DE).
/// - AC-M6-40-4 (a), (b), (d)–(f): lasting help as small text, «Check Again» action, running
///   restore progress bar, single «Resume» when paused, distinct icons (EN/DE).
/// - AC-M6-40-10 (a)–(d): dialog spacing, narrow toast placement above bars, deferred «Name is
///   required.», «Open Exclude Rules…» in run detail banner (wide/EN, wide/DE, narrow/DE).
#[test]
fn ac_m6_40_3_4_10_headings_messages_and_findings() {
    run_isolated_test(
        "ac_m6_40_3_4_10_headings_messages_and_findings",
        "KESTIC_M6_40_3_INNER",
        |root| {
            let (r, run) = rig_with_warning(root);
            for (layout, lang) in WIDE_EN_DE {
                s40b_smoke(root, "m6-forms-headings", layout, lang, &[]);
            }
            for (layout, lang) in WIDE_EN_DE {
                s40b_smoke(root, "m6-forms-messages", layout, lang, &[]);
            }
            for (layout, lang) in [("wide", "en"), ("wide", "de"), ("narrow", "de")] {
                s40b_smoke(
                    root,
                    "m6-forms-findings",
                    layout,
                    lang,
                    &[("KESTIC_SMOKE_RUN_ID", &run)],
                );
            }
            r.rig.daemon.stop();
        },
    );
}

fn s40c_start(root: &Path) -> Rig {
    Rig::start(root)
}

/// Waits until the last run of `backup` ended with `status`.
fn s40c_wait_for_run_end(r: &Rig, backup: &Backup, status: RunStatus) {
    wait_for_state(
        &r.rig.daemon.client,
        Duration::from_secs(30),
        "run end",
        |s| {
            let b = backup_summary(s, &backup.id);
            b.active_run.is_none()
                && b.last_run
                    .as_ref()
                    .is_some_and(|run| run.status() == status)
        },
    );
}

fn s40c_smoke(root: &Path, scene: &str, layout: &str, lang: &str, env: &[(&str, &str)]) {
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

fn s40c_smoke_ephemeral(root: &Path, scene: &str, layout: &str, lang: &str, env: &[(&str, &str)]) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_ephemeral_with_env(scene, layout, lang, &[], env);
}

/// AC-M6-40-5 & AC-M6-40-6 (a) on one shared daemon:
/// - AC-M6-40-6 (a): every `-symbolic` icon name of the GUI exists in the icon theme.
/// - AC-M6-40-5: (a) «History» without runs shows «No runs yet»; (b) «History» with a filter
///   without hits shows «No matching runs» and «Reset Filter»; (c) empty snapshot list shows
///   «Back Up Now» locked while running; (d) empty «Destinations» names every destination type.
///   Screenshots per state, English and German.
#[test]
fn ac_m6_40_5_6a_empty_states_and_symbolic_icons() {
    run_isolated_test(
        "ac_m6_40_5_6a_empty_states_and_symbolic_icons",
        "KESTIC_M6_40_5_INNER",
        |root| {
            let r = s40c_start(root);
            let names: Vec<String> = symbolic_icon_names().into_iter().collect();
            s40c_smoke_ephemeral(
                root,
                "m6-forms-icon-names",
                "wide",
                "en",
                &[("KESTIC_SMOKE_ICON_NAMES", names.join(",").as_str())],
            );
            for lang in ["en", "de"] {
                s40c_smoke(root, "m6-forms-empty-start", "wide", lang, &[]);
            }
            let dest = r.rig.add_destination("NAS", |_| {});
            // «Back Up Now» starts a run, so each language gets a backup that has not run.
            let home = r
                .rig
                .add_backup_to(&dest, "Home", |b| b.run_conditions = no_run_conditions());
            let work = r
                .rig
                .add_backup_to(&dest, "Work", |b| b.run_conditions = no_run_conditions());
            for (lang, backup) in [("en", &home), ("de", &work)] {
                // The held run stays active, so the scene sees «Back Up Now» locked during the run.
                r.rig.wrapper.hold("backup");
                s40c_smoke(
                    root,
                    "m6-forms-empty-snapshots",
                    "wide",
                    lang,
                    &[("KESTIC_SMOKE_BACKUP_ID", backup.id.as_str())],
                );
                r.rig.wrapper.release("backup");
                s40c_wait_for_run_end(&r, backup, RunStatus::Ok);
            }
            for lang in ["en", "de"] {
                s40c_smoke(root, "m6-forms-empty-filter", "wide", lang, &[]);
            }
            r.rig.daemon.stop();
        },
    );
}

/// AC-M6-40-6 (b), (c): (b) the attention emblem of the tab «Backups» (after a failed run) sits
/// on the tab's icon;
/// (c) the footer of the assistant and the filter bar of «History» keep
/// `Kirigami.Units.largeSpacing` to the window's edge. Wide and narrow, English and German.
#[test]
fn ac_m6_40_6_emblem_and_margins() {
    run_isolated_test(
        "ac_m6_40_6_emblem_and_margins",
        "KESTIC_M6_40_6_INNER",
        |root| {
            let r = s40c_start(root);
            let dest = r.rig.add_destination("NAS", |_| {});
            let home = r
                .rig
                .add_backup_to(&dest, "Home", |b| b.run_conditions = no_run_conditions());
            // Without its keys the repository refuses the password: the run fails and «Backups»
            // needs attention.
            fs::remove_dir_all(root.join("repo-NAS").join("keys")).expect("remove the keys");
            r.rig
                .daemon
                .client
                .start_backup(home.id.as_str())
                .expect("start backup");
            s40c_wait_for_run_end(&r, &home, RunStatus::Error);
            for (layout, lang) in [("wide", "en"), ("narrow", "de")] {
                s40c_smoke(root, "m6-forms-emblem-margins", layout, lang, &[]);
            }
            r.rig.daemon.stop();
        },
    );
}

/// Every icon name literal ending in `-symbolic` in the QML and in the GUI's Rust sources.
fn symbolic_icon_names() -> BTreeSet<String> {
    let root = workspace_root().join("gui/src");
    let mut names = BTreeSet::new();
    for ext in ["qml", "rs"] {
        for path in files_with_ext(&root, ext) {
            let text = fs::read_to_string(&path).expect("read a GUI source");
            for literal in text.split('"').skip(1).step_by(2) {
                let is_name = literal
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
                if is_name && literal.ends_with("-symbolic") {
                    names.insert(literal.to_string());
                }
            }
        }
    }
    names
}

fn m729_run_home_once(r: &DaemonRig, home: &Backup) {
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

fn m729_smoke_to(root: &Path, scene: &str, layout: &str, lang: &str, shot: &str) {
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
        &[],
    );
}

fn m729_smoke_ephemeral(root: &Path, scene: &str, layout: &str, lang: &str) {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    kestic_test_support::gui::SmokeContext {
        kestic_bin: &common::find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_ephemeral_with_env(scene, layout, lang, &[], &[]);
}

/// Issue #729: Verifies that `smoke_layout_invariants` catches right-edge overflow,
/// `paintedWidth` overflow, unexpected truncation, squashed buttons, `TextEdit` overflow,
/// and scrollbar overlap, while allowing opt-outs and horizontal scroll views.
#[test]
fn issue_729_layout_invariants_self_check() {
    run_isolated_test(
        "issue_729_layout_invariants_self_check",
        "KESTIC_M8_729_SELF_INNER",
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
            m729_smoke_ephemeral(root, "m8-729-self-check", "wide", "en");
            rig.daemon.stop();
        },
    );
}

fn run_layout_sweep_for_lang(test_name: &str, env_guard: &str, lang: &str) {
    run_isolated_test(test_name, env_guard, |root| {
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
        m729_run_home_once(&rig, &home);
        fs::write(src.join("file-2.txt"), "two").expect("write file-2");
        m729_run_home_once(&rig, &home);

        m729_smoke_to(
            root,
            "m8-729-layout-sweep",
            "wide",
            lang,
            "m8-729-new-backup",
        );
        rig.daemon.stop();
    });
}

/// Issue #729: Multi-screen layout-invariant sweep across narrow (`minWidth`), breakpoint edge
/// (`~34.5 gridUnit`), and wide (`1180x740`) layouts in English.
#[test]
fn issue_729_layout_invariants_sweep_en() {
    run_layout_sweep_for_lang(
        "issue_729_layout_invariants_sweep_en",
        "KESTIC_M8_729_SWEEP_EN_INNER",
        "en",
    );
}

/// Issue #729: Multi-screen layout-invariant sweep across narrow (`minWidth`), breakpoint edge
/// (`~34.5 gridUnit`), and wide (`1180x740`) layouts in German.
#[test]
fn issue_729_layout_invariants_sweep_de() {
    run_layout_sweep_for_lang(
        "issue_729_layout_invariants_sweep_de",
        "KESTIC_M8_729_SWEEP_DE_INNER",
        "de",
    );
}

#[test]
fn m8_s661_cross_tab_no_bleed_through_smoke() {
    run_isolated_test(
        "m8_s661_cross_tab_no_bleed_through_smoke",
        "KESTIC_M8_661_GUI_INNER",
        |root| {
            let variant = latest_variant();
            for (idx, (layout, lang)) in [
                ("narrow", "en"),
                ("narrow", "de"),
                ("wide", "en"),
                ("wide", "de"),
            ]
            .iter()
            .enumerate()
            {
                let sub_root = root.join(format!("{layout}-{lang}"));
                fs::create_dir_all(&sub_root).unwrap();
                let _fakes = StdFakes::start();
                let back_bus = format!("net.daester.Kestic661Back{idx}");
                let front_bus = format!("net.daester.Kestic661Front{idx}");
                let rig = DaemonRig::start_on(
                    &sub_root,
                    &variant,
                    "",
                    &back_bus,
                    datetime!(2026-12-18 10:00:00 UTC),
                    |o| o.enable_scheduler = false,
                );
                let alpha = rig.add_backup("Alpha", |_| {});
                // A second backup keeps the Restore tab on RestorePage (depth 1) in narrow mode
                // so same-tab RestorePage -> RestoreSnapshotsPage push is exercised.
                let _beta = rig.add_backup("Beta", |_| {});
                let client = &rig.daemon.client;

                fs::write(alpha.src_dir.join("alpha.txt"), b"ALPHA-1").unwrap();
                let alpha_run_1 = client
                    .start_backup(&alpha.backup_id_str)
                    .expect("StartBackup 1");
                wait_for_state(client, Duration::from_secs(30), "backup 1 ok", |s| {
                    s.recent_runs
                        .iter()
                        .find(|r| r.id().as_str() == alpha_run_1)
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                });

                fs::write(alpha.src_dir.join("alpha.txt"), b"ALPHA-2").unwrap();
                let alpha_run_2 = client
                    .start_backup(&alpha.backup_id_str)
                    .expect("StartBackup 2");
                wait_for_state(client, Duration::from_secs(30), "backup 2 ok", |s| {
                    s.recent_runs
                        .iter()
                        .find(|r| r.id().as_str() == alpha_run_2)
                        .is_some_and(|r| r.status() == RunStatus::Ok)
                });
                assert_ne!(alpha_run_1, alpha_run_2);

                let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated bus");
                let run_detail_hold = sub_root.join("run_detail.hold");
                let hold_for_daemon = run_detail_hold.clone();
                let _proxy = DelayedDaemon::start_gated(
                    &dbus_addr,
                    &front_bus,
                    &back_bus,
                    move |member, _| {
                        if member == "GetRunDetail" {
                            let start = Instant::now();
                            while hold_for_daemon.exists()
                                && start.elapsed() < Duration::from_secs(15)
                            {
                                thread::sleep(Duration::from_millis(20));
                            }
                        }
                    },
                );
                let snapshots_hold_str = format!("{}.snapshots", rig.wrapper.hold.display());
                let ls_hold_str = format!("{}.ls", rig.wrapper.hold.display());
                let run_detail_hold_str = run_detail_hold.to_string_lossy().into_owned();
                let loading_shot = kestic_test_support::workspace::workspace_root()
                    .join(format!(
                        "target/smoke-artifacts/m8-s661-loading-{layout}-{lang}.png"
                    ))
                    .to_string_lossy()
                    .into_owned();

                let scene = "m8-s661-cross-tab-transition";
                SmokeContext {
                    kestic_bin: &find_kestic_binary(),
                    iso: &IsolatedEnv::adopt(&sub_root),
                    dbus_addr: &dbus_addr,
                }
                .run_with_env(
                    scene,
                    layout,
                    lang,
                    &format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png"),
                    &["--bus-name", &front_bus, "--no-autostart"],
                    &[
                        ("KESTIC_SMOKE_ALPHA_ID", alpha.backup_id_str.as_str()),
                        ("KESTIC_SMOKE_DEST_ID", alpha.dest.id.as_str()),
                        ("KESTIC_SMOKE_ALPHA_RUN_ID", alpha_run_2.as_str()),
                        ("KESTIC_SMOKE_OLDER_RUN_ID", alpha_run_1.as_str()),
                        ("KESTIC_SMOKE_RUN_DETAIL_HOLD", run_detail_hold_str.as_str()),
                        ("KESTIC_SMOKE_SNAPSHOTS_HOLD", snapshots_hold_str.as_str()),
                        ("KESTIC_SMOKE_LS_HOLD", ls_hold_str.as_str()),
                        ("KESTIC_SMOKE_LOADING_SHOT", loading_shot.as_str()),
                    ],
                );

                let _ = fs::remove_file(&run_detail_hold);
                rig.wrapper.release("snapshots");
                rig.wrapper.release("ls");
                rig.daemon.stop();
            }
        },
    );
}

/// Issue #787 (#787-1 & #787-2): verifies dark & light `WrappedToolTip` drop-shadow RGBA + rendered
/// dark-mode halo luminance, `V-07` spacing tokens, single-tooltip exclusivity across cards/siblings,
/// `visible:` binding survival after closing, and closing when the host window becomes inactive.
#[test]
fn ac_m15_787_wrapped_tooltip_dark_shadow_and_exclusivity() {
    run_isolated_test(
        "ac_m15_787_wrapped_tooltip_dark_shadow_and_exclusivity",
        "KESTIC_M15_787_GUI_INNER",
        |root| {
            let smoke_rig = common::rigs::GuiSmokeRig::start_with(
                root,
                datetime!(2026-12-01 13:00:00 UTC),
                |o| {
                    o.enable_scheduler = false;
                },
            );
            let rig = &smoke_rig.rig;
            let dest = rig.add_destination("NAS", |_| {});
            let home = rig.add_backup_to(&dest, "Home", |b| b.run_conditions = no_run_conditions());
            let docs = rig.add_backup_to(&dest, "Dokumente", |b| {
                b.run_conditions = no_run_conditions();
            });

            for backup in [&home, &docs] {
                rig.daemon
                    .client
                    .start_backup(backup.id.as_str())
                    .expect("start backup");
                wait_for_state(
                    &rig.daemon.client,
                    Duration::from_secs(30),
                    "backup run completes",
                    |s| {
                        let b = backup_summary(s, &backup.id);
                        b.active_run.is_none()
                            && b.last_run
                                .as_ref()
                                .is_some_and(|run| run.status() == RunStatus::Ok)
                    },
                );
            }

            let iso = IsolatedEnv::adopt(root);
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            let ctx = SmokeContext {
                kestic_bin: &find_kestic_binary(),
                iso: &iso,
                dbus_addr: &dbus_addr,
            };

            let cases = [
                ("wide", "en", true, "m15-787-tooltip-dark-wide-en.png"),
                ("wide", "de", true, "m15-787-tooltip-dark-wide-de.png"),
                ("wide", "en", false, "m15-787-tooltip-light-wide-en.png"),
                ("narrow", "de", true, "m15-787-tooltip-dark-narrow-de.png"),
            ];

            for (layout, lang, dark, shot_name) in cases {
                common::po_translator::set_daemon_language(lang);
                set_dark_theme(&iso.cfg, dark);
                let rel_shot = format!("target/smoke-artifacts/{shot_name}");
                remove_smoke_png(&rel_shot);

                let mut extra_env: Vec<(&str, &str)> = vec![
                    ("TZ", "Europe/Zurich"),
                    ("KESTIC_SMOKE_EXPECT_DARK", if dark { "1" } else { "0" }),
                ];
                if dark {
                    extra_env.push(DARK_ICON_THEME_ENV);
                }

                ctx.run_with_env("m15-787-tooltip", layout, lang, &rel_shot, &[], &extra_env);

                if layout == "wide" {
                    assert_smoke_png(&rel_shot, (1180, 740));
                }
            }

            set_dark_theme(&iso.cfg, false);
            smoke_rig.stop();
        },
    );
}

/// C2: the scene `m6-qt-animation-race` ends a QtCore animation and starts a QML `Timer` in
/// the same pass of the event loop: (a) the run passes the smoke check, and (b) Qt prints
/// [`QT_ANIMATION_DRIVER_RACE`] as a whole line of its stderr. When a Qt release no longer
/// prints it, (b) fails: remove the exception in `smoke_warnings` together with this test and
/// the scene.
#[test]
fn qt_still_prints_the_animation_driver_race_line() {
    let fx = SmokeFixture::new("qt-anim-race", common::latest_restic());
    let _daemon = fx.daemon("en");

    // (a) `run_returning_stderr` asserts the smoke check before it returns.
    let stderr = fx.ctx().run_returning_stderr(
        "m6-qt-animation-race",
        "wide",
        "en",
        "target/smoke-artifacts/m6-qt-animation-race-wide-en.png",
        &[],
        &[],
    );
    assert!(
        stderr.lines().any(|line| line == QT_ANIMATION_DRIVER_RACE),
        "(b) Qt no longer prints `{QT_ANIMATION_DRIVER_RACE}`; remove the exception in \
         `smoke_warnings`, this test and the scene. stderr:\n{stderr}"
    );
}
