// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Consolidated offscreen GUI smoke suite for snapshot browsing, searching, comparing,
//! foreign/orphaned snapshots, unified snapshot lists, preview, tray «Restore Files…»,
//! and FUSE mount banners.

use crate::common;
use common::daemon_rig::{DaemonRig, GuiSmokeRig, TestDaemonOpts, spawn_test_daemon};
use common::fakes::{FakeSetup, StdFakes};
use common::fixtures::{
    RawSnapshot, add_local_destination, backup_dir, small_tree, write_file, write_snapshot,
};
use common::isolation::latest_variant;
use common::{
    click_dbusmenu_item, fetch_dbusmenu_items, find_kestic_binary, run_isolated_test,
    wait_for_sni_service,
};
use kestic_core::config::save_config;
use kestic_core::model::{Destination, DestinationKind, KeepCount, RunStatus};
use kestic_core::restic::ResticCommandSpec;
use kestic_core::restore::mount::{FuseMountDriver, MountError, MountedHandle};
use kestic_core::secrets::SecretStore;
use kestic_core::snapshot::query_list::QueryLimits;
use kestic_daemon::dbus_api::{BackendSecrets, KESTIC_BUS_NAME, KESTIC_INTERFACE_V1};
use kestic_test_support::config::load_config;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use kestic_test_support::repo_template::{copy_big_tree_template_repo, set_snapshot_tags};
use kestic_test_support::wait::try_poll_every;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, mpsc};
use std::thread;
use std::time::{Duration, Instant};
use time::macros::datetime;
use zbus::export::ordered_stream::OrderedStreamExt;
use zbus::fdo::MonitoringProxy;
use zbus::message::Type as MessageType;
use zbus::names::MemberName;
use zbus::{Connection, MatchRule, MessageStream, block_on};

fn run_smoke(
    root: &Path,
    scenario: &str,
    layout: &str,
    lang: &str,
    screenshot_rel: &str,
    args: &[&str],
    env: &[(&str, &str)],
) {
    let iso = IsolatedEnv::adopt(root);
    let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
    SmokeContext {
        kestic_bin: &find_kestic_binary(),
        iso: &iso,
        dbus_addr: &dbus_addr,
    }
    .run_with_env(scenario, layout, lang, screenshot_rel, args, env);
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

fn restore_env(root: &Path) -> (DaemonRig, StdFakes) {
    restore_env_with(
        root,
        &[
            ("2026-11-10 12:00:00", "desktop"),
            ("2026-11-14 12:00:00", "laptop"),
            ("2026-11-15 12:00:00", "laptop"),
        ],
    )
}

fn restore_env_with(root: &Path, snapshots: &[(&str, &str)]) -> (DaemonRig, StdFakes) {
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
        |o| o.enable_scheduler = false,
    );
    let repo = root.join("repo-NAS");
    let (dest, password) =
        add_local_destination(&rig.daemon.client, &variant.bin, &repo, "NAS", |_| {});
    let backup = rig.add_backup_to(&dest, "Home", |_| {});
    rig.add_backup_to(&dest, "Photos", |_| {});
    let tag = format!("kestic:{}", backup.id);
    for &(time, host) in snapshots {
        write_snapshot(
            &variant.bin,
            &repo,
            &password,
            root,
            &RawSnapshot {
                tag: &tag,
                time,
                host,
            },
        );
    }
    (rig, fakes)
}

/// Consolidated M4-S01 snapshot-list & keyboard/menu suite on one shared `restore_env`:
/// AC-M4-01-6, AC-M4-01-4, AC-M4-01-4 (b), AC-M4-01-8.
#[test]
fn ac_m4_01_4_6_8_restore_tab_keyboard_and_menu() {
    run_isolated_test(
        "ac_m4_01_4_6_8_restore_tab_keyboard_and_menu",
        "KESTIC_AC_M4_01_6_INNER",
        |root| {
            let (rig, _fakes) = restore_env(root);
            for (layout, lang) in [("wide", "en"), ("narrow", "de")] {
                run_smoke(
                    root,
                    "m4-restore-tab",
                    layout,
                    lang,
                    &smoke_artifact("restore-snapshot-list", layout, lang),
                    &[],
                    &[],
                );
            }
            for lang in ["en", "de"] {
                for scene in [
                    "m4-restore-keyboard",
                    "m4-tab-order",
                    "m4-focus-in-view",
                    "m4-snapshot-right-click",
                ] {
                    run_smoke_ephemeral(root, scene, "wide", lang, &[]);
                }
            }
            rig.daemon.stop();
        },
    );
}

fn browse_env(root: &Path, limits: QueryLimits) -> (DaemonRig, StdFakes) {
    browse_env_in(root, &root.join("trees"), limits)
}

fn browse_env_in(root: &Path, trees: &Path, limits: QueryLimits) -> (DaemonRig, StdFakes) {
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
            o.query_limits = limits;
        },
    );
    let repo = root.join("repo-NAS");
    let big = copy_big_tree_template_repo(&variant.bin, &repo);
    let dest =
        Destination::new("NAS", DestinationKind::Local { path: repo.clone() }).expect("dest");
    rig.daemon
        .client
        .add_destination(
            &dest,
            "connect",
            &big.repo.password,
            &BackendSecrets::default(),
        )
        .expect("add NAS destination");
    let backup = rig.add_backup_to(&dest, "Home", |_| {});
    let tag = format!("kestic:{}", backup.id);
    set_snapshot_tags(
        &variant.bin,
        &repo,
        &big.repo.password,
        &big.snapshot_id,
        &[&tag],
    );
    backup_dir(
        &variant.bin,
        &repo,
        &big.repo.password,
        &small_tree(trees),
        &RawSnapshot {
            tag: &tag,
            time: "2026-11-15 12:00:00",
            host: "laptop",
        },
    );
    (rig, fakes)
}

/// Consolidated M4-S03 folder-browsing suite on one shared `browse_env` (using `copy_big_tree_template_repo`):
/// AC-M4-03-3, AC-M4-03-1 (a, b) (keeps `m4-restore-browse-wide-en.png`), AC-M4-03-2 (c),
/// AC-M4-03-5, AC-M4-01-7, AC-M4-01-9, AC-M4-03-8.
#[test]
fn ac_m4_01_7_9_03_3_5_8_browse_list_and_keyboard() {
    run_isolated_test(
        "ac_m4_01_7_9_03_3_5_8_browse_list_and_keyboard",
        "KESTIC_AC_M4_03_3_INNER",
        |root| {
            let (rig, _fakes) = browse_env(root, QueryLimits::default());
            run_smoke(
                root,
                "m4-browse-keyboard",
                "wide",
                "en",
                &smoke_artifact("restore-browse", "wide", "en"),
                &[],
                &[],
            );
            run_smoke_ephemeral(root, "m4-browse-keyboard", "narrow", "de", &[]);
            assert!(
                rig.wrapper.of('S', "mount").is_empty(),
                "AC-M4-03-1 (b): browsing never uses restic mount"
            );
            for lang in ["en", "de"] {
                rig.wrapper.hold("ls");
                let calls_before = rig.wrapper.of('E', "ls").len();
                let typed = rig.wrapper.log.with_file_name("browse-typed");
                let release = {
                    let hold_prefix = rig.wrapper.hold.clone();
                    let typed = typed.clone();
                    thread::spawn(move || release_ls_when_typed(&hold_prefix, &typed))
                };
                run_smoke_ephemeral(
                    root,
                    "m4-browse-paging",
                    "wide",
                    lang,
                    &[("KESTIC_SMOKE_TYPED_MARKER", &typed.to_string_lossy())],
                );
                release.join().expect("release thread");
                rig.wrapper.release("ls");
                assert_eq!(
                    rig.wrapper.of('E', "ls").len() - calls_before,
                    1,
                    "AC-M4-03-5: one restic ls for the folder, all pages from the daemon"
                );
            }
            for lang in ["en", "de"] {
                run_smoke_ephemeral(root, "m4-list-tab-stop", "wide", lang, &[]);
                run_smoke_ephemeral(root, "m4-breakpoint", "wide", lang, &[]);
            }
            for (layout, lang) in [("wide", "en"), ("narrow", "de")] {
                run_smoke_ephemeral(root, "m4-browse-select-all", layout, lang, &[]);
            }
            rig.daemon.stop();
        },
    );
}

fn release_ls_when_typed(hold_prefix: &Path, typed: &Path) {
    try_poll_every(Duration::from_secs(60), Duration::from_millis(50), || {
        typed.exists().then_some(())
    })
    .unwrap_or_default();
    let _ = fs::remove_file(typed);
    let _ = fs::remove_file(format!("{}.ls", hold_prefix.display()));
}

/// AC-M4-03-7 (c): folder list over memory limit shows «Too many entries to show».
#[test]
fn ac_m4_03_7_list_over_the_limit_shows_too_many_entries() {
    run_isolated_test(
        "ac_m4_03_7_list_over_the_limit_shows_too_many_entries",
        "KESTIC_AC_M4_03_7_INNER",
        |root| {
            let limits = QueryLimits {
                per_query_bytes: 20_000,
                total_bytes: 40_000,
            };
            let (rig, _fakes) = browse_env(root, limits);
            for lang in ["en", "de"] {
                run_smoke_ephemeral(root, "m4-browse-too-large", "wide", lang, &[]);
            }
            rig.daemon.stop();
        },
    );
}

/// M4-S03: going back from a loading folder cancels its query, stopping `restic ls`.
#[test]
fn m4_s03_leaving_a_loading_folder_stops_restic_ls() {
    run_isolated_test(
        "m4_s03_leaving_a_loading_folder_stops_restic_ls",
        "KESTIC_M4_S03_LEAVE_INNER",
        |root| {
            let (rig, _fakes) = browse_env(root, QueryLimits::default());
            rig.wrapper.hold("ls");
            let armed = rig.wrapper.hold_armed_marker("ls");
            let armed_str = armed.to_string_lossy();
            run_smoke_ephemeral(
                root,
                "m4-browse-leave",
                "wide",
                "en",
                &[("KESTIC_SMOKE_HOLD_ARMED_FILE", armed_str.as_ref())],
            );
            try_poll_every(Duration::from_secs(15), Duration::from_millis(50), || {
                (!rig.wrapper.of('T', "ls").is_empty()).then_some(())
            })
            .unwrap_or_default();
            rig.wrapper.release("ls");
            assert_eq!(rig.wrapper.of('T', "ls").len(), 1, "restic ls got SIGTERM");
            rig.daemon.stop();
        },
    );
}

/// AC-M4-03-1 (a): breadcrumb draws each folder once and keeps literal plain text.
#[test]
fn ac_m4_03_1_breadcrumb_draws_each_folder_once() {
    run_isolated_test(
        "ac_m4_03_1_breadcrumb_draws_each_folder_once",
        "KESTIC_AC_M4_03_1_PATH_ROW_INNER",
        |root| {
            let trees = root.join("R&D <b>x<b>");
            let (rig, _fakes) = browse_env_in(root, &trees, QueryLimits::default());
            for lang in ["en", "de"] {
                run_smoke(
                    root,
                    "m4-browse-path-row",
                    "wide",
                    lang,
                    &smoke_artifact("restore-browse-path-row", "wide", lang),
                    &[],
                    &[],
                );
            }
            rig.daemon.stop();
        },
    );
}

fn search_env(root: &Path) -> (DaemonRig, StdFakes) {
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
        |o| o.enable_scheduler = false,
    );
    let repo = root.join("repo-NAS");
    let (dest, password) =
        add_local_destination(&rig.daemon.client, &variant.bin, &repo, "NAS", |_| {});
    let backup = rig.add_backup_to(&dest, "Home", |_| {});
    let tag = format!("kestic:{}", backup.id);
    let trees = root.join("trees");
    write_file(&trees.join("t1/src/Dokumente"), "bericht.pdf", "first");
    write_file(&trees.join("t2/src/Archiv/2026"), "bericht.pdf", "second");
    write_file(&trees.join("t3/src"), "other.txt", "other");
    for (src, time) in [
        ("t1/src", "2026-11-13 12:00:00"),
        ("t2/src", "2026-11-14 12:00:00"),
        ("t3/src", "2026-11-15 12:00:00"),
    ] {
        backup_dir(
            &variant.bin,
            &repo,
            &password,
            &trees.join(src),
            &RawSnapshot {
                tag: &tag,
                time,
                host: "laptop",
            },
        );
    }
    (rig, fakes)
}

/// Consolidated M4-S04 search suite: AC-M4-04-1, AC-M6-44-4, AC-M4-04-2, AC-M4-01-4 (b).
#[test]
fn ac_m4_04_and_01_4_b_search_results_and_actions() {
    run_isolated_test(
        "ac_m4_04_and_01_4_b_search_results_and_actions",
        "KESTIC_AC_M4_04_1_INNER",
        |root| {
            let (rig, _fakes) = search_env(root);
            run_smoke(
                root,
                "m4-search",
                "wide",
                "en",
                &smoke_artifact("restore-search", "wide", "en"),
                &[],
                &[],
            );
            run_smoke_ephemeral(root, "m4-search", "narrow", "de", &[]);
            for (layout, lang) in [("wide", "en"), ("narrow", "de")] {
                run_smoke_ephemeral(root, "m4-search-hit-restore", layout, lang, &[]);
            }
            for lang in ["en", "de"] {
                run_smoke_ephemeral(root, "m4-search-none", "wide", lang, &[]);
            }
            let hold_find = format!("{}.find", rig.wrapper.hold.display());
            for (layout, lang) in [("wide", "en"), ("wide", "de"), ("narrow", "de")] {
                run_smoke_ephemeral(
                    root,
                    "m4-search-header",
                    layout,
                    lang,
                    &[("KESTIC_SMOKE_HOLD_FIND", &hold_find)],
                );
                rig.wrapper.release("find");
            }
            rig.daemon.stop();
        },
    );
}

/// M4-S04: «Cancel» on a running search stops `restic find`.
#[test]
fn m4_s04_cancelling_a_search_stops_restic_find() {
    run_isolated_test(
        "m4_s04_cancelling_a_search_stops_restic_find",
        "KESTIC_M4_S04_CANCEL_INNER",
        |root| {
            let (rig, _fakes) = search_env(root);
            rig.wrapper.hold("find");
            let armed = rig.wrapper.hold_armed_marker("find");
            let armed_str = armed.to_string_lossy();
            run_smoke_ephemeral(
                root,
                "m4-search-cancel",
                "wide",
                "en",
                &[("KESTIC_SMOKE_HOLD_ARMED_FILE", armed_str.as_ref())],
            );
            try_poll_every(Duration::from_secs(15), Duration::from_millis(50), || {
                (!rig.wrapper.of('T', "find").is_empty()).then_some(())
            })
            .unwrap_or_default();
            rig.wrapper.release("find");
            assert_eq!(
                rig.wrapper.of('T', "find").len(),
                1,
                "restic find got SIGTERM"
            );
            rig.daemon.stop();
        },
    );
}

fn compare_env(root: &Path) -> (DaemonRig, StdFakes) {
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
        |o| o.enable_scheduler = false,
    );
    let repo = root.join("repo-NAS");
    let (dest, password) =
        add_local_destination(&rig.daemon.client, &variant.bin, &repo, "NAS", |_| {});
    let backup = rig.add_backup_to(&dest, "Home", |_| {});
    let tag = format!("kestic:{}", backup.id);
    let src = root.join("trees/home");
    let docs = src.join("docs");
    write_file(&docs, "a.txt", "a, first");
    write_file(&docs, "c.txt", "c");
    for i in 0..3 {
        write_file(&src, &format!("changed{i}.txt"), "before");
    }
    write_file(&src, "removed0.txt", "gone soon");
    let snapshot = |time: &str| {
        backup_dir(
            &variant.bin,
            &repo,
            &password,
            &src,
            &RawSnapshot {
                tag: &tag,
                time,
                host: "laptop",
            },
        );
    };
    snapshot("2026-11-13 12:00:00");
    write_file(&docs, "a.txt", "a, second version");
    write_file(&docs, "b.txt", "b");
    fs::remove_file(docs.join("c.txt")).expect("remove c.txt");
    for i in 0..3 {
        write_file(&src, &format!("changed{i}.txt"), "after, longer");
    }
    fs::remove_file(src.join("removed0.txt")).expect("remove removed0.txt");
    for i in 0..2 {
        write_file(&src, &format!("added{i}.txt"), "new");
    }
    snapshot("2026-11-14 12:00:00");
    snapshot("2026-11-15 12:00:00");
    (rig, fakes)
}

/// Consolidated M4-S02 compare suite: AC-M4-02-1, AC-M4-02-4, AC-M4-02-3.
#[test]
fn ac_m4_02_1_3_compare_snapshots_and_identical() {
    run_isolated_test(
        "ac_m4_02_1_3_compare_snapshots_and_identical",
        "KESTIC_AC_M4_02_1_SMOKE_INNER",
        |root| {
            let (rig, _fakes) = compare_env(root);
            run_smoke(
                root,
                "m4-compare",
                "wide",
                "en",
                &smoke_artifact("restore-compare", "wide", "en"),
                &[],
                &[],
            );
            run_smoke_ephemeral(root, "m4-compare", "narrow", "de", &[]);
            for lang in ["en", "de"] {
                run_smoke_ephemeral(root, "m4-compare-identical", "wide", lang, &[]);
            }
            rig.daemon.stop();
        },
    );
}

fn watch_gui_registration() -> mpsc::Receiver<()> {
    let (tx_ready, rx_ready) = mpsc::channel::<()>();
    let (tx_registered, rx_registered) = mpsc::channel::<()>();
    thread::spawn(move || {
        block_on(async move {
            let conn = Connection::session().await.expect("monitor session conn");
            let mut stream = MessageStream::from(&conn);
            let rule = MatchRule::builder()
                .msg_type(MessageType::MethodCall)
                .interface(KESTIC_INTERFACE_V1)
                .member("RegisterGui")
                .build()
                .expect("match rule for RegisterGui");
            MonitoringProxy::new(&conn)
                .await
                .expect("monitoring proxy")
                .become_monitor(&[rule], 0)
                .await
                .expect("BecomeMonitor");
            tx_ready.send(()).expect("monitor ready");
            while let Some(msg) = stream.next().await {
                let Ok(msg) = msg else {
                    continue;
                };
                if msg.header().member().map(MemberName::as_str) == Some("RegisterGui") {
                    tx_registered.send(()).expect("report RegisterGui");
                    return;
                }
            }
        });
    });
    rx_ready
        .recv_timeout(Duration::from_secs(10))
        .expect("bus monitor active");
    rx_registered
}

fn click_restore_files_when_marked(
    sni: &str,
    registered: &mpsc::Receiver<()>,
    marker: &Path,
) -> bool {
    const LIMIT: Duration = Duration::from_secs(60);
    let started = Instant::now();
    if registered.recv_timeout(LIMIT).is_err() {
        return false;
    }
    let marked = try_poll_every(
        LIMIT.saturating_sub(started.elapsed()),
        Duration::from_millis(50),
        || marker.exists().then_some(()),
    );
    if marked.is_none() {
        return false;
    }
    let conn = block_on(Connection::session()).expect("session conn");
    let entry = fetch_dbusmenu_items(&conn, sni)
        .into_iter()
        .find(|i| i.label == "Restore Files…" && i.enabled)
        .expect("an enabled «Restore Files…» in the tray menu");
    click_dbusmenu_item(&conn, sni, entry.id);
    true
}

/// AC-M4-05-24 (c): `--show-restore` and tray «Restore Files…» open the Restore tab.
#[test]
fn ac_m4_05_24_gui_started_from_the_tray_opens_the_restore_tab() {
    run_isolated_test(
        "ac_m4_05_24_gui_started_from_the_tray_opens_the_restore_tab",
        "KESTIC_AC_M4_05_24_SMOKE_INNER",
        |root| {
            let (rig, fakes) = restore_env(root);
            let sni = wait_for_sni_service(&fakes.sni_conn, Duration::from_secs(5));
            let marker = root.join("tray-click-marker");
            let registered = watch_gui_registration();
            let click = {
                let marker = marker.clone();
                thread::spawn(move || click_restore_files_when_marked(&sni, &registered, &marker))
            };
            run_smoke(
                root,
                "m4-show-restore",
                "wide",
                "en",
                &smoke_artifact("show-restore", "wide", "en"),
                &["--show-restore"],
                &[("KESTIC_SMOKE_TRAY_MARKER", &marker.to_string_lossy())],
            );
            assert!(
                click.join().expect("tray click thread"),
                "AC-M4-05-24 (c): «Restore Files…» was clicked in the tray menu"
            );
            rig.daemon.stop();
        },
    );
}

fn foreign_env(root: &Path) -> (DaemonRig, StdFakes) {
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
        |o| o.enable_scheduler = false,
    );
    let repo = root.join("repo-NAS");
    let (dest, password) =
        add_local_destination(&rig.daemon.client, &variant.bin, &repo, "NAS", |_| {});
    let backup = rig.add_backup_to(&dest, "Home", |_| {});
    let home_tag = format!("kestic:{}", backup.id);
    for (tag, time, host) in [
        (home_tag.as_str(), "2026-11-15 12:00:00", "laptop"),
        ("", "2026-11-08 21:14:00", "notebook"),
        ("kestic:x9", "2026-10-02 18:00:00", "notebook-alt"),
        ("kestic:y7", "2026-09-12 09:30:00", "desktop-alt"),
        ("kestic-meta:y7", "2026-09-12 09:31:00", "desktop-alt"),
    ] {
        let work = root.join(format!("work-{}", time.replace([' ', ':'], "-")));
        fs::create_dir_all(&work).expect("mkdir work");
        write_snapshot(
            &variant.bin,
            &repo,
            &password,
            &work,
            &RawSnapshot { tag, time, host },
        );
    }
    (rig, fakes)
}

/// Consolidated M4-S07 foreign & orphaned snapshots suite: AC-M4-07-8, AC-M6-50-4.
#[test]
fn ac_m4_07_8_and_m6_50_4_foreign_and_orphaned_snapshots() {
    run_isolated_test(
        "ac_m4_07_8_and_m6_50_4_foreign_and_orphaned_snapshots",
        "KESTIC_AC_M4_07_8_INNER",
        |root| {
            let (rig, _fakes) = foreign_env(root);
            run_smoke(
                root,
                "m4-foreign",
                "wide",
                "en",
                &smoke_artifact("restore-unassigned", "wide", "en"),
                &[],
                &[],
            );
            run_smoke_ephemeral(root, "m4-foreign", "narrow", "de", &[]);
            for lang in ["en", "de"] {
                run_smoke_ephemeral(root, "m4-foreign-tag", "wide", lang, &[]);
            }
            rig.daemon.stop();
        },
    );
}

/// AC-M4-01-7 (b) & AC-M4-01-4 (b): snapshot list scrolling and fixed search field.
#[test]
fn ac_m4_01_7_b_and_01_4_b_snapshot_list_and_search_field_in_view() {
    run_isolated_test(
        "ac_m4_01_7_b_and_01_4_b_snapshot_list_and_search_field_in_view",
        "KESTIC_AC_M4_01_7_B_INNER",
        |root| {
            let times: Vec<String> = (1..=30)
                .map(|day| format!("2026-10-{day:02} 12:00:00"))
                .collect();
            let snapshots: Vec<(&str, &str)> =
                times.iter().map(|t| (t.as_str(), "laptop")).collect();
            let (rig, _fakes) = restore_env_with(root, &snapshots);
            for lang in ["en", "de"] {
                run_smoke_ephemeral(root, "m4-list-page-keys", "wide", lang, &[]);
                run_smoke_ephemeral(root, "m4-search-field-fixed", "wide", lang, &[]);
            }
            rig.daemon.stop();
        },
    );
}

/// Issue #573: unifying snapshot lists (Option A).
#[test]
fn m7_s573_unify_snapshots_smoke() {
    run_isolated_test(
        "m7_s573_unify_snapshots_smoke",
        "KESTIC_M7_573_GUI_INNER",
        |root| {
            let smoke_rig =
                GuiSmokeRig::start_with(root, datetime!(2026-12-12 10:00:00 UTC), |o| {
                    o.enable_scheduler = false;
                });
            let rig = smoke_rig.rig;
            let alpha = rig.add_backup("Alpha", |_| {});
            let beta = rig.add_backup("<b>Beta &amp; Work</b>", |_| {});
            let ro = rig.add_backup("ReadOnly", |_| {});
            let broken = rig.add_backup("Broken", |_| {});
            let client = &rig.daemon.client;
            for (fx, name, bytes) in [
                (&alpha, "alpha.txt", b"ALPHA".as_slice()),
                (&beta, "beta.txt", b"BETA".as_slice()),
                (&ro, "ro.txt", b"RO".as_slice()),
            ] {
                fs::write(fx.src_dir.join(name), bytes).unwrap();
                let run_id = client.start_backup(&fx.backup_id_str).expect("StartBackup");
                common::state_wait::wait_for_state(
                    client,
                    Duration::from_secs(30),
                    "backup ok",
                    |s| {
                        s.recent_runs
                            .iter()
                            .find(|r| r.id().as_str() == run_id)
                            .is_some_and(|r| r.status() == RunStatus::Ok)
                    },
                );
            }
            let cfg_path = rig.daemon.config_path.clone();
            let clock = Arc::clone(&rig.clock);
            let wrapper = rig.wrapper;
            rig.daemon.stop();
            let mut cfg = load_config(&cfg_path).expect("load config");
            for d in &mut cfg.destinations {
                if d.id == ro.dest.id {
                    d.read_only = true;
                }
            }
            save_config(&cfg_path, &cfg).expect("save read_only flag");
            fs::remove_dir_all(broken.repo_dir.join("keys")).expect("remove keys");
            let mut opts = TestDaemonOpts::new("", KESTIC_BUS_NAME, &wrapper.path, clock);
            opts.enable_scheduler = false;
            let daemon = spawn_test_daemon(root, opts);
            let scene = "m7-s573-unify-snapshots";
            let beta_tag = format!("kestic:{}", beta.backup_id_str);
            let alpha_tag = format!("kestic:{}", alpha.backup_id_str);
            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                fs::write(&wrapper.log, "").expect("clear wrapper log");
                run_smoke(
                    root,
                    scene,
                    layout,
                    lang,
                    &format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png"),
                    &[],
                    &[
                        ("KESTIC_SMOKE_BETA_ID", beta.backup_id_str.as_str()),
                        ("KESTIC_SMOKE_RO_ID", ro.backup_id_str.as_str()),
                        ("KESTIC_SMOKE_BROKEN_ID", broken.backup_id_str.as_str()),
                    ],
                );
                let snap_calls = wrapper.of('S', "snapshots");
                assert!(
                    snap_calls.iter().any(|e| e.detail.contains(&beta_tag)),
                    "{layout}-{lang}: expected ListBackupSnapshots for Beta ({beta_tag}); calls: {snap_calls:?}"
                );
                assert!(
                    !snap_calls.iter().any(|e| e.detail.contains(&alpha_tag)),
                    "{layout}-{lang}: must not double-load firstRestoreId Alpha ({alpha_tag}); calls: {snap_calls:?}"
                );
            }
            daemon.stop();
        },
    );
}

/// Issue #579: Restore tab placeholder avoids eager snapshot queries.
#[test]
fn m7_s579_restore_placeholder_smoke() {
    run_isolated_test(
        "m7_s579_restore_placeholder_smoke",
        "KESTIC_M7_579_GUI_INNER",
        |root| {
            let smoke_rig =
                GuiSmokeRig::start_with(root, datetime!(2026-12-13 10:00:00 UTC), |o| {
                    o.enable_scheduler = false;
                });
            let rig = smoke_rig.rig;
            let alpha = rig.add_backup("Alpha", |_| {});
            let beta = rig.add_backup("Beta", |_| {});
            let scene = "m7-s579-restore-placeholder";
            let alpha_tag = format!("kestic:{}", alpha.backup_id_str);
            let beta_tag = format!("kestic:{}", beta.backup_id_str);
            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                fs::write(&rig.wrapper.log, "").expect("clear wrapper log");
                run_smoke(
                    root,
                    scene,
                    layout,
                    lang,
                    &format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png"),
                    &[],
                    &[],
                );
                let snap_calls = rig.wrapper.of('S', "snapshots");
                assert!(
                    snap_calls.is_empty(),
                    "{layout}-{lang}: expected zero restic snapshots calls, got {snap_calls:?}"
                );
                fs::write(&rig.wrapper.log, "").expect("clear wrapper log before select-one");
                run_smoke(
                    root,
                    "m7-s579-select-one",
                    layout,
                    lang,
                    &format!("target/smoke-artifacts/m7-s579-select-one-{layout}-{lang}.png"),
                    &[],
                    &[],
                );
                let select_calls = rig.wrapper.of('S', "snapshots");
                assert!(
                    !select_calls.is_empty()
                        && select_calls.iter().all(|e| e.detail.contains(&alpha_tag)),
                    "{layout}-{lang}: selecting Alpha must only query {alpha_tag}, got {select_calls:?}"
                );
                assert!(
                    !select_calls.iter().any(|e| e.detail.contains(&beta_tag)),
                    "{layout}-{lang}: selecting Alpha must not query {beta_tag}: {select_calls:?}"
                );
                run_smoke(
                    root,
                    "m7-s579-check-overview",
                    layout,
                    lang,
                    &format!("target/smoke-artifacts/m7-s579-check-overview-{layout}-{lang}.png"),
                    &[],
                    &[],
                );
            }
            rig.daemon.stop();
        },
    );
}

/// Issue #574: «Snapshots» tab label and cached async snapshot preview on `BackupDetailPage`.
#[test]
fn m8_s574_snapshots_tab_and_backup_preview() {
    run_isolated_test(
        "m8_s574_snapshots_tab_and_backup_preview",
        "KESTIC_M8_574_GUI_INNER",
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
                let alpha = rig.add_backup("Alpha", |b| {
                    b.retention.keep_last = Some(KeepCount::Unlimited);
                });
                let offline = rig.add_backup("Offline", |_| {});
                let client = &rig.daemon.client;
                for (name, bytes) in [
                    ("a.bin", b"AAA".as_slice()),
                    ("b.bin", b"BBB".as_slice()),
                    ("c.bin", b"CCC".as_slice()),
                ] {
                    fs::write(alpha.src_dir.join(name), bytes).unwrap();
                    let run_id = client
                        .start_backup(&alpha.backup_id_str)
                        .expect("StartBackup");
                    common::state_wait::wait_for_state(
                        client,
                        Duration::from_secs(30),
                        "backup ok",
                        |s| {
                            s.recent_runs
                                .iter()
                                .find(|r| r.id().as_str() == run_id)
                                .is_some_and(|r| r.status() == RunStatus::Ok)
                        },
                    );
                }
                fs::write(offline.src_dir.join("off.bin"), b"OFF").unwrap();
                let off_run_id = client
                    .start_backup(&offline.backup_id_str)
                    .expect("StartBackup Offline");
                common::state_wait::wait_for_state(
                    client,
                    Duration::from_secs(30),
                    "offline backup ok",
                    |s| {
                        s.recent_runs
                            .iter()
                            .find(|r| r.id().as_str() == off_run_id)
                            .is_some_and(|r| r.status() == RunStatus::Ok)
                    },
                );
                fs::remove_dir_all(&offline.repo_dir).expect("remove offline repo");
                rig.wrapper.hold("snapshots");
                let hold_marker = format!("{}.snapshots", rig.wrapper.hold.display());
                let alpha_tag = format!("kestic:{}", alpha.backup_id_str);
                let before_alpha_calls = rig
                    .wrapper
                    .of('S', "snapshots")
                    .into_iter()
                    .filter(|inv| inv.detail.contains(&alpha_tag))
                    .count();
                let scene = "m8-s574-snapshots-preview";
                run_smoke(
                    &sub_root,
                    scene,
                    layout,
                    lang,
                    &format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png"),
                    &[],
                    &[("KESTIC_SMOKE_HOLD_SNAPSHOTS", hold_marker.as_str())],
                );
                let after_alpha_calls: Vec<_> = rig
                    .wrapper
                    .of('S', "snapshots")
                    .into_iter()
                    .filter(|inv| inv.detail.contains(&alpha_tag))
                    .collect();
                let alpha_smoke_calls = after_alpha_calls.len() - before_alpha_calls;
                assert_eq!(
                    alpha_smoke_calls, 2,
                    "{layout}-{lang}: expected 1 cached preview + 1 RestoreSnapshotsPage call for Alpha, got {alpha_smoke_calls}: {after_alpha_calls:?}"
                );
                rig.daemon.stop();
            }
        },
    );
}

struct SmokeMountedHandle {
    mount_point: PathBuf,
    unmount_busy_marker: PathBuf,
}

impl MountedHandle for SmokeMountedHandle {
    fn is_alive(&mut self) -> bool {
        true
    }

    fn unmount(&mut self) -> Result<(), MountError> {
        if self.unmount_busy_marker.exists() {
            return Err(MountError::Busy("Device or resource busy".into()));
        }
        let _ = fs::remove_dir_all(&self.mount_point);
        Ok(())
    }

    fn unmount_force(&mut self) -> Result<(), MountError> {
        let _ = fs::remove_dir_all(&self.mount_point);
        Ok(())
    }
}

struct SmokeMountDriver {
    fuse_fail_marker: PathBuf,
    unmount_busy_marker: PathBuf,
    snapshot_short_id: Arc<Mutex<Option<String>>>,
}

impl FuseMountDriver for SmokeMountDriver {
    fn check_fuse_available(&self) -> Result<(), MountError> {
        if self.fuse_fail_marker.exists() {
            Err(MountError::FuseUnavailable(
                "fusermount3 missing in smoke test".into(),
            ))
        } else {
            Ok(())
        }
    }

    fn start_mount(
        &self,
        _spec: &ResticCommandSpec,
        _dest: &Destination,
        _secret_store: &dyn SecretStore,
        mount_point: &Path,
        _shutdown_flag: &AtomicBool,
    ) -> Result<Box<dyn MountedHandle>, MountError> {
        self.check_fuse_available()?;
        fs::create_dir_all(mount_point.join("snapshots"))
            .map_err(|e| MountError::Io(e.to_string()))?;
        if let Some(short) = self.snapshot_short_id.lock().unwrap().as_deref() {
            fs::create_dir_all(mount_point.join("ids").join(short))
                .map_err(|e| MountError::Io(e.to_string()))?;
        }
        Ok(Box::new(SmokeMountedHandle {
            mount_point: mount_point.to_path_buf(),
            unmount_busy_marker: self.unmount_busy_marker.clone(),
        }))
    }
}

/// Issue #552: «Mount as Folder…» banner, literal escaping, `ShowCommandDialog`, and errors.
#[test]
fn ac_m8_552_5_gui_mount_banner_and_show_command() {
    run_isolated_test(
        "ac_m8_552_5_gui_mount_banner_and_show_command",
        "KESTIC_M8_552_GUI_INNER",
        |root| {
            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                let sub_root = root.join(format!("{layout}-{lang}"));
                fs::create_dir_all(&sub_root).unwrap();
                let fuse_fail_marker = sub_root.join("fuse-fail.marker");
                let unmount_busy_marker = sub_root.join("unmount-busy.marker");
                let snapshot_short_id = Arc::new(Mutex::new(None));
                let smoke_rig =
                    GuiSmokeRig::start_with(&sub_root, datetime!(2026-12-15 00:00:00 UTC), |o| {
                        o.enable_scheduler = false;
                        o.mount_driver = Some(Arc::new(SmokeMountDriver {
                            fuse_fail_marker: fuse_fail_marker.clone(),
                            unmount_busy_marker: unmount_busy_marker.clone(),
                            snapshot_short_id: Arc::clone(&snapshot_short_id),
                        }));
                    });
                let rig = smoke_rig.rig;
                let alpha = rig.add_backup("Alpha", |b| {
                    b.retention.keep_last = Some(KeepCount::Unlimited);
                });
                let mut updated_dest = alpha.dest;
                updated_dest.name = "NAS <1> & Docs".to_string();
                let rev = rig
                    .daemon
                    .client
                    .get_state()
                    .unwrap()
                    .destinations
                    .into_iter()
                    .find(|d| d.destination.id == updated_dest.id)
                    .unwrap()
                    .revision;
                rig.daemon
                    .client
                    .update_destination(
                        &updated_dest,
                        "connect",
                        "",
                        &Default::default(),
                        false,
                        &rev,
                    )
                    .expect("rename destination");
                let run_id = rig
                    .daemon
                    .client
                    .start_backup(alpha.backup.id.as_str())
                    .expect("start_backup");
                let st = common::state_wait::wait_for_state(
                    &rig.daemon.client,
                    Duration::from_secs(60),
                    "backup ok",
                    |s| {
                        s.recent_runs
                            .iter()
                            .find(|r| r.id().as_str() == run_id)
                            .is_some_and(|r| r.status() == RunStatus::Ok)
                    },
                );
                assert!(
                    st.recent_runs
                        .iter()
                        .any(|r| r.id().as_str() == run_id && r.status() == RunStatus::Ok)
                );
                let snaps = rig
                    .daemon
                    .client
                    .list_backup_snapshots(alpha.backup.id.as_str())
                    .expect("list_backup_snapshots");
                let short_id = snaps
                    .current_snapshots
                    .first()
                    .expect("snapshot created")
                    .short_id
                    .clone();
                *snapshot_short_id.lock().unwrap() = Some(short_id.clone());
                let scene = "m8-s552-mount";
                let screenshot = format!("target/smoke-artifacts/{scene}-{layout}-{lang}.png");
                let marker_str = fuse_fail_marker.to_string_lossy().into_owned();
                let busy_marker_str = unmount_busy_marker.to_string_lossy().into_owned();
                run_smoke(
                    &sub_root,
                    scene,
                    layout,
                    lang,
                    &screenshot,
                    &[],
                    &[
                        ("KESTIC_SMOKE_FUSE_FAIL_MARKER", marker_str.as_str()),
                        ("KESTIC_SMOKE_UNMOUNT_BUSY_MARKER", busy_marker_str.as_str()),
                        ("KESTIC_SMOKE_SNAPSHOT_SHORT_ID", short_id.as_str()),
                    ],
                );
                assert!(
                    Path::new(&screenshot).exists() || Path::new("..").join(&screenshot).exists(),
                    "screenshot {screenshot} missing"
                );
                rig.daemon.stop();
            }
        },
    );
}
