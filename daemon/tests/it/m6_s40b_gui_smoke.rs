// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S40b offscreen GUI smoke tests against an in-process daemon on an isolated session bus:
//! highlighted rows, headings and buttons, help texts, messages and banners, dialogs, toasts and
//! the name check of the destination form. English and German.

use crate::common;

use common::m3::{
    M3Rig, StdFakes, add_local_destination, backup_summary, latest_variant, wait_for_state,
};
use common::m4::{RawSnapshot, write_snapshot};
use common::run_isolated_test;
use kestic_core::model::{Backup, Destination, RunConditions, RunStatus};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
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

fn no_conditions(b: &mut Backup) {
    b.run_conditions = RunConditions {
        require_ac_power: false,
        require_network: false,
        ..RunConditions::default()
    };
}

/// Starts `backup` and waits until its run ended with `status`; returns the run id.
fn run_to(r: &Rig, backup: &Backup, status: RunStatus) -> String {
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
    let r = start(root);
    let variant = latest_variant();
    let repo = root.join("repo-NAS");
    let (dest, password): (Destination, String) =
        add_local_destination(&r.rig.daemon.client, &variant.bin, &repo, "NAS", |_| {});
    let home = r.rig.add_backup_to(&dest, "Home", no_conditions);
    run_to(&r, &home, RunStatus::Ok);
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
    let r = start(root);
    let dest = r.rig.add_destination("NAS", |_| {});
    let home = r.rig.add_backup_to(&dest, "Home", no_conditions);
    run_to(&r, &home, RunStatus::Ok);
    let warn = r.rig.add_backup_to(&dest, "Warn", no_conditions);
    let bad = root.join("src-Warn").join("unreadable.secret");
    fs::write(&bad, b"cannot read me").expect("write unreadable file");
    fs::set_permissions(&bad, fs::Permissions::from_mode(0o000)).expect("chmod 000");
    let run = run_to(&r, &warn, RunStatus::Warning);
    fs::set_permissions(&bad, fs::Permissions::from_mode(0o644)).expect("chmod back");
    (r, run)
}

fn smoke(root: &Path, scene: &str, layout: &str, lang: &str, env: &[(&str, &str)]) {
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
                smoke(root, "m6-forms-rows", layout, lang, &[]);
            }
            r.rig.daemon.stop();
        },
    );
}

/// AC-M6-40-3 (a), (c) to (e): (a) the headings of the detail and edit pages are sections
/// (level 3, a large gap above) or sub-sections (level 4); (c) the buttons that open a menu
/// carry ▾; (d) the buttons that open a dialog or an assistant end with «…»; (e) navigation rows
/// show a chevron and no «…». English and German.
#[test]
fn ac_m6_40_3_headings_and_buttons() {
    run_isolated_test(
        "ac_m6_40_3_headings_and_buttons",
        "KESTIC_M6_40_3_INNER",
        |root| {
            let (r, _) = rig_with_warning(root);
            for (layout, lang) in WIDE_EN_DE {
                smoke(root, "m6-forms-headings", layout, lang, &[]);
            }
            r.rig.daemon.stop();
        },
    );
}

/// AC-M6-40-4 (a), (b), (d) to (f): (a) lasting help is small text, not a message; (b) «Check
/// Again» is the action of the message without a drive; (d) the banner of a running restore shows
/// a progress bar; (e) paused, «Resume» shows once; (f) «Resume Schedules» and «Back Up All Now»
/// show different icons. (c) is a unit test of the restore dialog's texts. English and German.
#[test]
fn ac_m6_40_4_help_and_messages() {
    run_isolated_test(
        "ac_m6_40_4_help_and_messages",
        "KESTIC_M6_40_4_INNER",
        |root| {
            let (r, _) = rig_with_warning(root);
            for (layout, lang) in WIDE_EN_DE {
                smoke(root, "m6-forms-messages", layout, lang, &[]);
            }
            r.rig.daemon.stop();
        },
    );
}

/// AC-M6-40-10: (a) a gap between title and text in «Add to Exclude Rules?» and «Trust This
/// Server?»; (b) in the narrow window toasts stand above the action bar and the tab bar and do
/// not overlap; (c) «Name is required.» shows only after an edit of the field or a try to go on;
/// (d) the action in the banner of the run detail reads «Open Exclude Rules…», so «Add to Exclude
/// Rules…» stands there once. English and German.
#[test]
fn ac_m6_40_10_open_findings() {
    run_isolated_test(
        "ac_m6_40_10_open_findings",
        "KESTIC_M6_40_10_INNER",
        |root| {
            let (r, run) = rig_with_warning(root);
            for layout in ["wide", "narrow"] {
                for lang in ["en", "de"] {
                    smoke(
                        root,
                        "m6-forms-findings",
                        layout,
                        lang,
                        &[("KESTIC_SMOKE_RUN_ID", &run)],
                    );
                }
            }
            r.rig.daemon.stop();
        },
    );
}
