// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S10 against an in-process daemon on an isolated session bus with real restic: the
//! overview warns about a destination without a recovery kit, with its name as typed;
//! «Create Kit…» opens its kit page, «Later» hides the warning, and while the destination is
//! unreachable or its stored password is rejected the action is disabled with the reason
//! (offscreen, English and German, wide and narrow).

use crate::common;

use common::m3::{
    M3Daemon, M3DaemonOpts, StdFakes, add_local_backup, dest_summary, latest_variant,
    spawn_m3_daemon, wait_for_state,
};
use common::run_isolated_test;
use kestic_core::keys::recovery_kit::kit_hint_snooze_path;
use kestic_core::restic::SECRET_KIND_REPO;
use kestic_core::secrets::{SecretStore, SecretValue};
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::password::strong_password;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

const SUB: &str = "gui";

fn smoke(root: &Path, scene: &str, (layout, lang): (&str, &str), env: &[(&str, &str)]) {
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

/// Where the GUI keeps «Later» of the kit hint.
fn snooze_file(root: &Path) -> PathBuf {
    let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
    kit_hint_snooze_path(&iso.state.join("kestic"))
}

fn start(root: &Path) -> (M3Daemon, PathBuf) {
    let bin = latest_variant().bin;
    fs::create_dir_all(root.join(SUB)).expect("work dir");
    let daemon = spawn_m3_daemon(root, M3DaemonOpts::on_request(SUB, KESTIC_BUS_NAME, &bin));
    (daemon, bin)
}

/// AC-M6-10-1 (a): a destination connected without a kit is named in a warning on the
/// overview, also with markup characters or a long name in it; «Create Kit…» is enabled and
/// opens its kit page; refreshing the overview keeps the same warning, and rebuilding the warnings
/// puts none off. «Later» and × hide the warning and keep that in the GUI's state directory.
#[test]
fn ac_m6_10_1_missing_kit_in_overview() {
    run_isolated_test(
        "ac_m6_10_1_missing_kit_in_overview",
        "KESTIC_AC_M6_10_1_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let (daemon, bin) = start(root);
            for (backup, layout_lang) in [
                ("<i>NAS & Co", ("wide", "en")),
                (
                    "External drive in the office with a rather long name",
                    ("narrow", "de"),
                ),
            ] {
                let fixture = add_local_backup(&daemon.client, &bin, root, SUB, backup, |_| {});
                smoke(
                    root,
                    "m6-kit-hint",
                    layout_lang,
                    &[
                        ("KESTIC_SMOKE_DEST_ID", fixture.dest.id.as_str()),
                        ("KESTIC_SMOKE_KIT_NAME", &fixture.dest.name),
                    ],
                );
                daemon
                    .client
                    .remove_backup(&fixture.backup_id_str)
                    .expect("remove the backup for the next scene");
                daemon
                    .client
                    .remove_destination(fixture.dest.id.as_str())
                    .expect("remove the destination for the next scene");
            }

            let fixture = add_local_backup(&daemon.client, &bin, root, SUB, "Later", |_| {});
            assert!(
                !snooze_file(root).exists(),
                "nothing put off yet, also not by refreshing the overview"
            );
            smoke(
                root,
                "m6-kit-hint-later",
                ("wide", "de"),
                &[
                    ("KESTIC_SMOKE_DEST_ID", fixture.dest.id.as_str()),
                    ("KESTIC_SMOKE_KIT_NAME", &fixture.dest.name),
                ],
            );
            let kept = fs::read_to_string(snooze_file(root)).expect("«Later» is kept");
            assert!(
                kept.contains(fixture.dest.id.as_str()),
                "«Later» is kept for this destination: {kept}"
            );

            let closed = add_local_backup(&daemon.client, &bin, root, SUB, "Closed", |_| {});
            smoke(
                root,
                "m6-kit-hint-close",
                ("narrow", "en"),
                &[
                    ("KESTIC_SMOKE_DEST_ID", closed.dest.id.as_str()),
                    ("KESTIC_SMOKE_KIT_NAME", &closed.dest.name),
                ],
            );
            let kept = fs::read_to_string(snooze_file(root)).expect("× is kept");
            assert!(
                kept.contains(closed.dest.id.as_str()),
                "× puts the hint off like «Later»: {kept}"
            );
            daemon.stop();
        },
    );
}

/// AC-M6-10-3 (a), (b): while the destination without a kit is unreachable, or restic rejects
/// its stored password (exit 12), the overview shows «Create Kit…» disabled with the reason.
#[test]
fn ac_m6_10_3_blocked_kit_in_overview() {
    run_isolated_test(
        "ac_m6_10_3_blocked_kit_in_overview",
        "KESTIC_AC_M6_10_3_GUI_INNER",
        |root| {
            let _fakes = StdFakes::start();
            let (daemon, bin) = start(root);
            let client = &daemon.client;

            let fixture = add_local_backup(client, &bin, root, SUB, "NAS", |_| {});
            let moved = fixture.repo_dir.with_extension("away");
            fs::rename(&fixture.repo_dir, &moved).expect("move the repository away");
            client.check_availability(true).expect("check");
            wait_for_state(client, Duration::from_secs(10), "unreachable", |s| {
                !dest_summary(s, &fixture.dest.id).availability.reachable
            });
            smoke(
                root,
                "m6-kit-hint-blocked",
                ("wide", "en"),
                &[
                    ("KESTIC_SMOKE_DEST_ID", fixture.dest.id.as_str()),
                    ("KESTIC_SMOKE_KIT_NAME", &fixture.dest.name),
                    ("KESTIC_SMOKE_KIT_BLOCK", "unreachable"),
                ],
            );
            fs::rename(&moved, &fixture.repo_dir).expect("move the repository back");
            client.check_availability(true).expect("check");

            common::isolated_secret_store()
                .set_secret(
                    fixture.dest.id.as_str(),
                    SECRET_KIND_REPO,
                    &SecretValue::from_str_secret(strong_password()),
                )
                .expect("overwrite the stored password");
            client.start_backup(&fixture.backup_id_str).expect("start");
            wait_for_state(client, Duration::from_secs(60), "exit 12", |s| {
                let d = dest_summary(s, &fixture.dest.id);
                d.password_rejected && d.availability.reachable
            });
            smoke(
                root,
                "m6-kit-hint-blocked",
                ("narrow", "de"),
                &[
                    ("KESTIC_SMOKE_DEST_ID", fixture.dest.id.as_str()),
                    ("KESTIC_SMOKE_KIT_NAME", &fixture.dest.name),
                    ("KESTIC_SMOKE_KIT_BLOCK", "password_rejected"),
                ],
            );
            daemon.stop();
        },
    );
}
