// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S51 against an in-process daemon on an isolated session bus: the repository ID and the
//! format version in the state of a destination, and the «Repository» line of its detail page
//! (offscreen, English and German).

use crate::common;

use common::m3::{dest_summary, wait_for_state};
use common::run_isolated_test;
use std::fs;
use std::time::Duration;

fn smoke(root: &std::path::Path, (layout, lang): (&str, &str), tag: &str, env: &[(&str, &str)]) {
    let scene = "m6-forms-destination-repository";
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
        &format!("target/smoke-artifacts/{scene}{tag}-{layout}-{lang}.png"),
        &[],
        env,
    );
}

/// AC-M6-51-1 (a), (b): a destination that was connected has its repository ID in `GetState`
/// and, while it is reachable, the format version; (a) once it is unreachable the ID is still
/// there and (b) the version is gone. The detail page names both. English and German.
#[test]
fn ac_m6_51_1_destination_detail_shows_the_repository() {
    run_isolated_test(
        "ac_m6_51_1_destination_detail_shows_the_repository",
        "KESTIC_M6_51_1_INNER",
        |root| {
            let smoke_rig = common::rigs::GuiSmokeRig::start(root);
            let rig = &smoke_rig.rig;
            let dest = rig.add_destination("NAS", |_| {});
            let client = &rig.daemon.client;
            let state = client.get_state().expect("GetState");
            let summary = dest_summary(&state, &dest.id);
            let id = summary.repository_id.clone().expect("(a) repository ID");
            assert_eq!(id.len(), 64, "(a) 64 digits: {id}");
            assert!(id.bytes().all(|b| b.is_ascii_hexdigit()), "(a) hex: {id}");
            assert_eq!(summary.repository_format_version, Some(2), "(b) version 2");
            for layout_lang in [("wide", "en"), ("narrow", "de")] {
                smoke(
                    root,
                    layout_lang,
                    "",
                    &[
                        ("KESTIC_SMOKE_REPOSITORY_ID", id.as_str()),
                        ("KESTIC_SMOKE_REPOSITORY_VERSION", "2"),
                    ],
                );
            }

            let kestic_core::model::DestinationKind::Local { path } = &dest.kind else {
                panic!("a local destination");
            };
            let moved = path.with_extension("away");
            fs::rename(path, &moved).expect("move the repository away");
            client.check_availability(true).expect("CheckAvailability");
            let state = wait_for_state(client, Duration::from_secs(30), "unreachable", |s| {
                !dest_summary(s, &dest.id).availability.reachable
            });
            let summary = dest_summary(&state, &dest.id);
            assert_eq!(
                summary.repository_id.as_deref(),
                Some(id.as_str()),
                "(a) the ID stays while unreachable"
            );
            assert_eq!(
                summary.repository_format_version, None,
                "(b) no version while unreachable"
            );
            smoke(
                root,
                ("wide", "en"),
                "-unreachable",
                &[
                    ("KESTIC_SMOKE_REPOSITORY_ID", id.as_str()),
                    ("KESTIC_SMOKE_REPOSITORY_VERSION", ""),
                ],
            );
            smoke_rig.stop();
        },
    );
}
