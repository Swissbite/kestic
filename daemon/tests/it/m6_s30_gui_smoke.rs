// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S30 offscreen GUI smoke tests against an in-process daemon on an isolated session bus:
//! the layout of the destination forms and the fingerprint of an unknown SSH server.

use crate::common;

use common::m3::{FakeSetup, M3Rig, StdFakes, latest_variant};
use common::run_isolated_test;
use kestic_core::destination::sftp::KnownHostsPaths;
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::sftp_server::SftpServerGuard;
use std::fs;
use std::path::Path;
use time::macros::datetime;

fn rig(root: &Path) -> M3Rig {
    rig_with_ssh_config(root, None)
}

/// Like `rig`; `ssh_config` is the `-F` file of the daemon's ssh calls.
fn rig_with_ssh_config(root: &Path, ssh_config: Option<&Path>) -> M3Rig {
    M3Rig::start_on(
        root,
        &latest_variant(),
        "",
        KESTIC_BUS_NAME,
        datetime!(2026-12-01 10:00:00 UTC),
        |opts| opts.ssh_config = ssh_config.map(Path::to_path_buf),
    )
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

/// The edit page of a local destination whose path is changed to a folder with another
/// repository: the result of the connection test and «Add as New Destination…» show.
fn edit_page_scene(
    name: &str,
    env_name: &str,
    scene: &'static str,
    layouts: &'static [(&str, &str)],
) {
    run_isolated_test(name, env_name, |root| {
        let _fakes = StdFakes::start_with(FakeSetup::default());
        let rig = rig(root);
        let (dest, password) = common::m3::add_local_destination(
            &rig.daemon.client,
            &rig.variant.bin,
            &root.join("repo"),
            "Disk",
            |_| {},
        );
        let other = root.join("other");
        let out = std::process::Command::new(&rig.variant.bin)
            .args(["-r", &other.to_string_lossy(), "--no-cache", "init"])
            .env("RESTIC_PASSWORD", &password)
            .output()
            .expect("restic init");
        assert!(out.status.success(), "restic init: {out:?}");
        for (layout, lang) in layouts {
            smoke(
                root,
                scene,
                layout,
                lang,
                &[
                    ("KESTIC_SMOKE_DEST_ID", dest.id.as_str()),
                    ("KESTIC_SMOKE_OTHER_PATH", &other.to_string_lossy()),
                ],
            );
        }
        rig.daemon.stop();
    });
}

/// AC-M6-30-1 (a): on the edit page of a destination in a wide window, the label column of the
/// form starts at the left edge of the message and of «Add as New Destination…», in English and
/// German. The C++ scene measures it.
#[test]
fn ac_m6_30_1_edit_form_starts_at_the_message_edge() {
    edit_page_scene(
        "ac_m6_30_1_edit_form_starts_at_the_message_edge",
        "KESTIC_M6_30_1_INNER",
        "m6-form-edges",
        &[("wide", "en"), ("wide", "de")],
    );
}

/// AC-M6-30-2 (a): the result of «Test Connection» stands directly below the button.
#[test]
fn ac_m6_30_2_connection_result_below_test_button() {
    edit_page_scene(
        "ac_m6_30_2_connection_result_below_test_button",
        "KESTIC_M6_30_2_INNER",
        "m6-form-result",
        &[("wide", "en"), ("wide", "de"), ("narrow", "en")],
    );
}

/// AC-M6-30-5 (a): in the generic form the header «Name»/«Value» sits directly above the first
/// variable row.
#[test]
fn ac_m6_30_5_variable_header_directly_above_first_row() {
    run_isolated_test(
        "ac_m6_30_5_variable_header_directly_above_first_row",
        "KESTIC_M6_30_5_INNER",
        |root| {
            let _fakes = StdFakes::start_with(FakeSetup::default());
            let rig = rig(root);
            for (layout, lang) in [("wide", "en"), ("wide", "de"), ("narrow", "en")] {
                smoke(root, "m6-form-variables", layout, lang, &[]);
            }
            rig.daemon.stop();
        },
    );
}

/// AC-M6-30-6: in «Trust This Server?» (a) Tab reaches the fingerprint, (b) it can be selected
/// and copied with Ctrl+A and Ctrl+C, and (c) it is in its accessible name.
#[test]
fn ac_m6_30_6_host_key_fingerprint_by_keyboard() {
    run_isolated_test(
        "ac_m6_30_6_host_key_fingerprint_by_keyboard",
        "KESTIC_M6_30_6_INNER",
        |root| {
            let _fakes = StdFakes::start_with(FakeSetup::default());
            let server = SftpServerGuard::start(&root.join("sshd"));
            let rig = rig_with_ssh_config(root, Some(&server.ssh_config));
            let paths = KnownHostsPaths::from_env().expect("known_hosts paths");
            let listed = std::process::Command::new("ssh-keygen")
                .args(["-l", "-E", "sha256", "-f"])
                .arg(root.join("sshd").join("host_key.pub"))
                .output()
                .expect("ssh-keygen -l");
            let fingerprint = String::from_utf8_lossy(&listed.stdout)
                .split_whitespace()
                .nth(1)
                .unwrap_or_default()
                .to_string();
            let port = server.port.to_string();
            for (layout, lang) in [("wide", "en"), ("wide", "de")] {
                let _ = fs::remove_file(&paths.kestic);
                let repo = root.join(format!("sftp-repo-{layout}-{lang}"));
                smoke(
                    root,
                    "m6-form-host-key",
                    layout,
                    lang,
                    &[
                        ("KESTIC_SMOKE_SFTP_PORT", &port),
                        ("KESTIC_SMOKE_SFTP_USER", &server.user),
                        ("KESTIC_SMOKE_SFTP_PATH", &repo.to_string_lossy()),
                        ("KESTIC_SMOKE_SFTP_FINGERPRINT", &fingerprint),
                    ],
                );
            }
            rig.daemon.stop();
        },
    );
}
