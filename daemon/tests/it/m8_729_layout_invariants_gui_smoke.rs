// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! Issue #729 offscreen GUI smoke tests: reusable layout-invariant checker self-check
//! and multi-screen narrow/breakpoint/wide layout sweep in EN and DE.

use crate::common;

use common::m3::{
    M3Rig, StdFakes, backup_summary, latest_variant, no_run_conditions as no_conditions,
    wait_for_state,
};
use common::run_isolated_test;
use kestic_core::model::{Backup, RunStatus};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use std::fs;
use std::path::Path;
use std::time::Duration;
use time::macros::datetime;

fn run_home_once(r: &M3Rig, home: &Backup) {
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

fn smoke_to(root: &Path, scene: &str, layout: &str, lang: &str, shot: &str) {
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

fn smoke_ephemeral(root: &Path, scene: &str, layout: &str, lang: &str) {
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
            let rig = M3Rig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 10:00:00 UTC),
                |o| o.enable_scheduler = false,
            );
            smoke_ephemeral(root, "m8-729-self-check", "wide", "en");
            rig.daemon.stop();
        },
    );
}

fn run_layout_sweep_for_lang(test_name: &str, env_guard: &str, lang: &str) {
    run_isolated_test(test_name, env_guard, |root| {
        let _fakes = StdFakes::start();
        let rig = M3Rig::start_on(
            root,
            &latest_variant(),
            "",
            KESTIC_BUS_NAME,
            datetime!(2026-12-01 10:00:00 UTC),
            |o| o.enable_scheduler = false,
        );
        let dest = rig.add_destination("NAS", |_| {});
        let home = rig.add_backup_to(&dest, "Home", |b| {
            b.run_conditions = no_conditions();
        });
        let src = root.join("src-Home");
        fs::write(src.join("file-1.txt"), "one").expect("write file-1");
        run_home_once(&rig, &home);
        fs::write(src.join("file-2.txt"), "two").expect("write file-2");
        run_home_once(&rig, &home);

        smoke_to(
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
