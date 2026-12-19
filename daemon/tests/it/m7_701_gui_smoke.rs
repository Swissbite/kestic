// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Issue #701 offscreen GUI smoke tests:
//! - AC-M7-701-1: Stale-data marker and cached state retention when daemon becomes unreachable.
//! - AC-M7-701-2: Offline drive prompt & dimmed last-known snapshots with stale marker.
//! - AC-M7-701-3: Tray left-click toggles main window (hide/show/restore) while «Open Kestic»
//!   always shows it.

use crate::common::{
    click_dbusmenu_item, fetch_dbusmenu_items, find_kestic_binary, latest_restic,
    run_isolated_test, start_fake_sni_watcher, wait_for_file, wait_for_sni_service,
};
use kestic_core::model::{Backup, Destination, DestinationKind, RunStatus, Source};
use kestic_daemon::dbus_api::{BackendSecrets, KESTIC_BUS_NAME, KESTIC_OBJECT_PATH, KesticClient};
use kestic_test_support::gui::{DaemonProcessGuard, IsolatedEnv, SmokeContext, SmokeFixture};
use std::fs;
use std::thread;
use std::time::Duration;
use zbus::{Connection, block_on};

fn connect_bus(addr: &str) -> (Connection, KesticClient) {
    let conn = block_on(async {
        zbus::connection::Builder::address(addr)
            .build()
            .await
            .expect("connect bus")
    });
    let client = KesticClient::from_connection(conn.clone(), KESTIC_BUS_NAME, KESTIC_OBJECT_PATH);
    (conn, client)
}

fn setup_backup_with_snapshot(fx: &SmokeFixture, client: &KesticClient, lang: &str) -> String {
    let repo_dir = fx.iso.root.join("repo-701");
    let src_dir = fx.iso.root.join("src-701");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");
    fs::create_dir_all(&src_dir).expect("mkdir src");
    fs::write(src_dir.join("notes.txt"), b"hello 701\n").expect("write sample");

    let dest =
        Destination::new("USB-Disk", DestinationKind::Local { path: repo_dir }).expect("dest");
    client
        .add_destination(&dest, "init", "pw-701-smoke!", &BackendSecrets::default())
        .expect("add dest");
    let mut backup = Backup::new("Documents", Source::folder(&src_dir), dest.id).expect("backup");
    backup.run_conditions = Default::default();
    let bid = client.add_backup(&backup).expect("add backup");
    let run_id = client.start_backup(&bid).expect("start backup");

    kestic_test_support::wait::wait_until_within(
        Duration::from_secs(30),
        "setup backup did not finish",
        || {
            let detail = client.get_run_detail(&run_id).expect("get run detail");
            !matches!(detail.run.status(), RunStatus::Pending | RunStatus::Running)
        },
    );
    let detail = client.get_run_detail(&run_id).expect("get run detail");
    assert_eq!(
        detail.run.status(),
        RunStatus::Ok,
        "setup backup failed ({lang}): {:?}",
        detail.run
    );
    bid
}

#[test]
fn m7_701_stale_state_on_unreachable_daemon() {
    for (lang, layout, suffix) in [
        ("en", "wide", "en-wide"),
        ("de", "wide", "de-wide"),
        ("en", "narrow", "en-narrow"),
        ("de", "narrow", "de-narrow"),
    ] {
        let fx = SmokeFixture::new(&format!("m7-701-stale-{suffix}"), latest_restic());
        let _daemon = fx.daemon(lang);
        let (_, client) = connect_bus(&fx.dbus.address);

        let repo_dir = fx.iso.root.join("repo-stale");
        let src_dir = fx.iso.root.join("src-stale");
        fs::create_dir_all(&repo_dir).expect("mkdir repo");
        fs::create_dir_all(&src_dir).expect("mkdir src");
        let dest =
            Destination::new("Local", DestinationKind::Local { path: repo_dir }).expect("dest");
        client
            .add_destination(&dest, "init", "pw-701-stale!", &BackendSecrets::default())
            .expect("add dest");
        let backup = Backup::new("Docs", Source::folder(&src_dir), dest.id).expect("backup");
        client.add_backup(&backup).expect("add backup");

        let out = format!("target/smoke-artifacts/m7-701-stale-{suffix}.png");
        fx.ctx().run(
            "m7-701-stale-state",
            layout,
            lang,
            &out,
            &["--no-autostart"],
        );
    }
}

#[test]
fn m7_701_offline_drive_snapshots() {
    for (lang, layout, suffix) in [
        ("en", "wide", "en-wide"),
        ("de", "wide", "de-wide"),
        ("en", "narrow", "en-narrow"),
        ("de", "narrow", "de-narrow"),
    ] {
        let fx = SmokeFixture::new(&format!("m7-701-offline-{suffix}"), latest_restic());
        let _daemon = fx.daemon(lang);
        let (_, client) = connect_bus(&fx.dbus.address);
        let bid = setup_backup_with_snapshot(&fx, &client, lang);
        let out = format!("target/smoke-artifacts/m7-701-offline-drive-{suffix}.png");
        fx.ctx().run_with_env(
            "m7-701-offline-drive",
            layout,
            lang,
            &out,
            &["--no-autostart"],
            &[("KESTIC_SMOKE_BACKUP_ID", &bid)],
        );
    }
}

#[test]
fn m7_701_tray_toggle_window() {
    run_isolated_test(
        "m7_701_tray_toggle_window",
        "KESTIC_M7_701_TRAY_TOGGLE_GUI",
        |root| {
            let watcher_conn = start_fake_sni_watcher();
            let kestic = find_kestic_binary();
            let iso = IsolatedEnv::adopt(root);
            let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("dbus addr");
            let _daemon = DaemonProcessGuard::spawn(&kestic, &iso, &dbus_addr, "en");
            let sni_svc = wait_for_sni_service(&watcher_conn, Duration::from_secs(5));
            let client_conn = block_on(Connection::session()).expect("session conn");

            let step_dir = root.join("tray-steps");
            fs::create_dir_all(&step_dir).expect("mkdir tray-steps");
            let step_dir_bg = step_dir.clone();

            let driver = thread::spawn(move || {
                wait_for_file(&step_dir_bg.join("ready"), Duration::from_secs(15));

                let activate_sni = || {
                    block_on(async {
                        let proxy = zbus::Proxy::new(
                            &client_conn,
                            sni_svc.as_str(),
                            "/StatusNotifierItem",
                            "org.kde.StatusNotifierItem",
                        )
                        .await
                        .expect("sni proxy");
                        let _: () = proxy
                            .call("Activate", &(0_i32, 0_i32))
                            .await
                            .expect("SNI Activate");
                    });
                };

                // (b) Visible -> Activate hides window.
                activate_sni();
                wait_for_file(&step_dir_bg.join("hidden"), Duration::from_secs(10));

                // (c) Hidden -> Activate shows window.
                activate_sni();
                wait_for_file(&step_dir_bg.join("minimized"), Duration::from_secs(10));

                // (c) Minimized -> Activate restores window.
                activate_sni();
                wait_for_file(&step_dir_bg.join("show_check"), Duration::from_secs(10));

                // (d) Hidden -> «Open Kestic» menu item emits ShowWindowRequested and shows window.
                let items = fetch_dbusmenu_items(&client_conn, &sni_svc);
                let open_item = items
                    .iter()
                    .find(|i| i.label == "Open Kestic")
                    .expect("Open Kestic");
                click_dbusmenu_item(&client_conn, &sni_svc, open_item.id);

                // (d) Visible -> «Open Kestic» keeps window visible.
                wait_for_file(
                    &step_dir_bg.join("show_visible_check"),
                    Duration::from_secs(10),
                );
                click_dbusmenu_item(&client_conn, &sni_svc, open_item.id);

                // (d) Minimized -> «Open Kestic» restores minimized window.
                wait_for_file(
                    &step_dir_bg.join("show_minimized_check"),
                    Duration::from_secs(10),
                );
                click_dbusmenu_item(&client_conn, &sni_svc, open_item.id);
            });

            let step_str = step_dir.to_string_lossy().to_string();
            let ctx = SmokeContext {
                kestic_bin: &kestic,
                iso: &iso,
                dbus_addr: &dbus_addr,
            };
            ctx.run_with_env(
                "m7-701-tray-toggle",
                "wide",
                "en",
                "target/smoke-artifacts/m7-701-tray-toggle.png",
                &["--no-autostart"],
                &[("KESTIC_SMOKE_TRAY_DIR", &step_str)],
            );
            driver.join().expect("tray driver thread");
        },
    );
}
