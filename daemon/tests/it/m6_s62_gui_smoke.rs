// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

#![forbid(unsafe_code)]

//! M6-S62 offscreen GUI smoke test against an in-process daemon on an isolated session bus:
//! «Confirm Key Again…» for an SFTP server whose host key in Kestic's known_hosts changed.

use crate::common;

use common::m3::{FakeSetup, M3Rig, StdFakes, latest_variant};
use common::run_isolated_test;
use kestic_core::destination::sftp::KnownHostsPaths;
use kestic_daemon::dbus_api::KESTIC_BUS_NAME;
use kestic_test_support::sftp_server::SftpServerGuard;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use time::macros::datetime;

/// The SHA256 fingerprint of the public key file `pub_file`.
fn fingerprint(pub_file: &Path) -> String {
    let listed = std::process::Command::new("ssh-keygen")
        .args(["-l", "-E", "sha256", "-f"])
        .arg(pub_file)
        .output()
        .expect("ssh-keygen -l");
    assert!(
        listed.status.success(),
        "ssh-keygen -l {}",
        pub_file.display()
    );
    String::from_utf8_lossy(&listed.stdout)
        .split_whitespace()
        .nth(1)
        .expect("fingerprint in the output of ssh-keygen -l")
        .to_string()
}

/// AC-M6-62-5: after a connection test against a server whose stored key changed, (a) the
/// result stays an error and offers «Confirm Key Again…» instead of «Trust Server…»; (b) its
/// dialog shows the stored and the new fingerprint, both in their accessible names, and the
/// warning; (c) «Cancel» takes the focus and Return does not accept the key; (d) «Accept New
/// Key» lets the test pass and Kestic's known_hosts holds the new key.
#[test]
fn ac_m6_62_5_confirm_key_again_in_the_form() {
    run_isolated_test(
        "ac_m6_62_5_confirm_key_again_in_the_form",
        "KESTIC_M6_62_5_INNER",
        |root| {
            let _fakes = StdFakes::start_with(FakeSetup::default());
            let sshd = root.join("sshd");
            let server = SftpServerGuard::start(&sshd);
            let rig = M3Rig::start_on(
                root,
                &latest_variant(),
                "",
                KESTIC_BUS_NAME,
                datetime!(2026-12-01 10:00:00 UTC),
                |opts| opts.ssh_config = Some(server.ssh_config.clone()),
            );
            let paths = KnownHostsPaths::from_env().expect("known_hosts paths");
            let old_line = server.other_key_line();
            let old_print = fingerprint(&sshd.join("other_host_key.pub"));
            let new_print = fingerprint(&sshd.join("host_key.pub"));
            let port = server.port.to_string();
            let iso = kestic_test_support::gui::IsolatedEnv::adopt(root);
            let dbus_addr =
                std::env::var("DBUS_SESSION_BUS_ADDRESS").expect("isolated session bus");
            for lang in ["en", "de"] {
                fs::create_dir_all(paths.kestic.parent().expect("parent")).expect("data dir");
                fs::write(&paths.kestic, format!("{old_line}\n")).expect("seed known_hosts");
                fs::set_permissions(&paths.kestic, fs::Permissions::from_mode(0o600))
                    .expect("chmod known_hosts");
                let repo = root.join(format!("sftp-repo-{lang}"));
                let scene = "m6-host-key-replace";
                kestic_test_support::gui::SmokeContext {
                    kestic_bin: &common::find_kestic_binary(),
                    iso: &iso,
                    dbus_addr: &dbus_addr,
                }
                .run_with_env(
                    scene,
                    "wide",
                    lang,
                    &format!("target/smoke-artifacts/{scene}-wide-{lang}.png"),
                    &[],
                    &[
                        ("KESTIC_SMOKE_SFTP_PORT", &port),
                        ("KESTIC_SMOKE_SFTP_USER", &server.user),
                        ("KESTIC_SMOKE_SFTP_PATH", &repo.to_string_lossy()),
                        ("KESTIC_SMOKE_SFTP_FINGERPRINT", &new_print),
                        ("KESTIC_SMOKE_SFTP_OLD_FINGERPRINT", &old_print),
                    ],
                );
                let stored = fs::read_to_string(&paths.kestic).expect("read known_hosts");
                assert_eq!(
                    stored,
                    format!("{}\n", server.known_hosts_line()),
                    "(d) {lang}: Kestic's known_hosts holds only the new key"
                );
            }
            rig.daemon.stop();
        },
    );
}
