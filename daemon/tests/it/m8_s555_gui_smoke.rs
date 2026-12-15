// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Issue #555 offscreen GUI smoke test: reachable refresh action on `OverviewPage` when a
//! destination is marked unreachable, and prompt status recovery upon re-probe.

use crate::common;
use common::m3::{M3Rig, StdFakes, connect_rest_repo, latest_variant, wait_for_state};
use common::{find_kestic_binary, run_isolated_test};
use kestic_core::model::{Destination, DestinationKind};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::gui::{IsolatedEnv, SmokeContext};
use kestic_test_support::tools::RestServerGuard;
use kestic_test_support::wait::wait_until_within;
use std::fs;
use std::thread;
use std::time::Duration;
use time::macros::datetime;

#[test]
fn m8_s555_overview_unreachable_refresh_smoke() {
    run_isolated_test(
        "m8_s555_overview_unreachable_refresh_smoke",
        "KESTIC_M8_555_GUI_INNER",
        |root| {
            let variant = latest_variant();
            for (layout, lang) in [
                ("wide", "en"),
                ("wide", "de"),
                ("narrow", "en"),
                ("narrow", "de"),
            ] {
                let sub_root = root.join(format!("{layout}-{lang}"));
                fs::create_dir_all(&sub_root).unwrap();
                let _fakes = StdFakes::start();
                let rig = M3Rig::start_on(
                    &sub_root,
                    &variant,
                    "",
                    KESTIC_BUS_NAME,
                    datetime!(2026-12-14 10:00:00 UTC),
                    |o| o.enable_scheduler = false,
                );
                let rest_data = sub_root.join("rest-data");
                let mut rest = RestServerGuard::start_no_auth(&rest_data);
                let rest_port = rest.port;
                let rest_dest = Destination::new(
                    "HomeNAS",
                    DestinationKind::Rest {
                        url: rest.url.clone(),
                        username: None,
                    },
                )
                .expect("rest dest");
                connect_rest_repo(&rig.daemon.client, &variant.bin, &rest, &rest_dest);
                let _bk = rig.add_backup_to(&rest_dest, "Documents", |_| {});

                // Stop NAS/REST server and probe so the destination is marked unreachable.
                rest.stop();
                let avail = rig
                    .daemon
                    .client
                    .check_availability(true)
                    .expect("CheckAvailability");
                assert!(avail.destinations.iter().any(|d| !d.reachable));
                wait_for_state(
                    &rig.daemon.client,
                    Duration::from_secs(10),
                    "unreachable",
                    |s| s.destinations.iter().any(|d| !d.availability.reachable),
                );

                let restart_req = sub_root.join("restart.req");
                let restart_done = sub_root.join("restart.done");
                let req_bg = restart_req.clone();
                let done_bg = restart_done.clone();
                let rest_data_bg = rest_data;
                let restarter = thread::spawn(move || {
                    wait_until_within(Duration::from_secs(20), "restart request", || {
                        req_bg.exists()
                    });
                    let guard = RestServerGuard::start_on_port(&rest_data_bg, rest_port, None);
                    fs::write(&done_bg, b"ok").expect("write restart done");
                    guard
                });

                let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated bus");
                let scene = "m8-s555-unreachable-refresh";
                let req_str = restart_req.to_string_lossy().into_owned();
                let done_str = restart_done.to_string_lossy().into_owned();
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
                    &[],
                    &[
                        ("KESTIC_SMOKE_RESTART_REQ", req_str.as_str()),
                        ("KESTIC_SMOKE_RESTART_DONE", done_str.as_str()),
                    ],
                );

                let _restarted_rest = restarter.join().expect("restarter thread");
                rig.daemon.stop();
            }
        },
    );
}
