// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! #485 (`AC-M6-36-13`): the `.deb` ships a systemd user drop-in for the XDG-autostart-generated
//! daemon unit (`app-net.daester.Kestic.daemon@autostart.service`) so Plasma logout sends
//! `SIGTERM` only to the Kestic daemon (`KillMode=mixed`) and grants enough time for the daemon's
//! 10 s graceful shutdown (`TimeoutStopSec=15s`).

use super::find_deb_package;
use kestic_test_support::tools::short_tempdir;
use kestic_test_support::workspace::workspace_root;
use std::fs;
use std::process::Command;

const DROPIN_REL: &str =
    "usr/lib/systemd/user/app-net.daester.Kestic.daemon@autostart.service.d/shutdown.conf";

/// Parses all non-empty, non-comment `(section, key, value)` entries in a systemd unit/drop-in.
fn unit_entries(content: &str) -> Vec<(String, String, String)> {
    let mut section = String::new();
    let mut entries = Vec::new();
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = name.trim().to_string();
            continue;
        }
        let (key, value) = line
            .split_once('=')
            .unwrap_or_else(|| panic!("invalid systemd drop-in line: {line}"));
        entries.push((
            section.clone(),
            key.trim().to_string(),
            value.trim().to_string(),
        ));
    }
    entries
}

/// #485-1d (`AC-M6-36-13`): the `.deb` packages the systemd user drop-in at
/// `/usr/lib/systemd/user/app-net.daester.Kestic.daemon@autostart.service.d/shutdown.conf`
/// with mode 0644, `[Service]` directives `KillMode=mixed` and `TimeoutStopSec=15s`, while
/// keeping `/etc/xdg/autostart/net.daester.Kestic.daemon.desktop` as the autostart conffile.
#[test]
fn deb_contains_systemd_user_shutdown_dropin() {
    let deb_path = find_deb_package();
    let expected_tar_entry = format!("./{DROPIN_REL}");

    // (a) `dpkg-deb -c` lists the drop-in at the exact path with mode 0644.
    let contents_out = Command::new("dpkg-deb")
        .arg("-c")
        .arg(&deb_path)
        .output()
        .expect("run dpkg-deb -c");
    assert!(contents_out.status.success(), "dpkg-deb -c failed");
    let contents = String::from_utf8_lossy(&contents_out.stdout);
    let dropin_line = contents
        .lines()
        .find(|line| line.split_whitespace().last() == Some(expected_tar_entry.as_str()))
        .unwrap_or_else(|| {
            panic!(".deb missing `{expected_tar_entry}` in:\n{contents}");
        });
    assert!(
        dropin_line.starts_with("-rw-r--r--"),
        "drop-in must be packaged with mode 0644, got: {dropin_line}"
    );

    // (b) Extracted drop-in matches the repo source and sets only `[Service]`
    // `KillMode=mixed` and `TimeoutStopSec=15s`.
    let temp = short_tempdir("kestic-m6-shutdown-dropin");
    let root = temp.path().join("root");
    let extract_status = Command::new("dpkg-deb")
        .arg("-x")
        .arg(&deb_path)
        .arg(&root)
        .status()
        .expect("run dpkg-deb -x");
    assert!(extract_status.success(), "dpkg-deb -x failed");

    let packaged = fs::read_to_string(root.join(DROPIN_REL)).expect("read packaged drop-in");
    let source = fs::read_to_string(workspace_root().join(
        "packaging/systemd/user/app-net.daester.Kestic.daemon@autostart.service.d/shutdown.conf",
    ))
    .expect("read source drop-in");
    assert_eq!(
        packaged, source,
        "packaged drop-in must match source file in packaging/"
    );

    let entries = unit_entries(&packaged);
    assert_eq!(
        entries,
        vec![
            (
                "Service".to_string(),
                "KillMode".to_string(),
                "mixed".to_string()
            ),
            (
                "Service".to_string(),
                "TimeoutStopSec".to_string(),
                "15s".to_string()
            ),
        ],
        "drop-in must define only [Service] KillMode=mixed and TimeoutStopSec=15s"
    );

    // (c) Autostart desktop entry remains intact and is a conffile, while the /usr/lib drop-in
    // is not marked as a conffile.
    let autostart =
        fs::read_to_string(root.join("etc/xdg/autostart/net.daester.Kestic.daemon.desktop"))
            .expect("read packaged autostart desktop");
    assert!(
        autostart
            .lines()
            .any(|line| line == "Exec=kestic daemon --autostart"),
        "packaged autostart desktop missing Exec=kestic daemon --autostart:\n{autostart}"
    );
    assert!(
        autostart
            .lines()
            .any(|line| line == "TryExec=/usr/bin/kestic"),
        "packaged autostart desktop missing TryExec=/usr/bin/kestic:\n{autostart}"
    );

    let ctrl_dir = temp.path().join("ctrl");
    let ctrl_status = Command::new("dpkg-deb")
        .arg("-e")
        .arg(&deb_path)
        .arg(&ctrl_dir)
        .status()
        .expect("run dpkg-deb -e");
    assert!(ctrl_status.success(), "dpkg-deb -e failed");

    let conffiles = fs::read_to_string(ctrl_dir.join("conffiles")).expect("read conffiles");
    assert!(
        conffiles
            .lines()
            .any(|line| line.trim() == "/etc/xdg/autostart/net.daester.Kestic.daemon.desktop"),
        "autostart desktop file must remain a conffile:\n{conffiles}"
    );
    assert!(
        !conffiles
            .lines()
            .any(|line| line.trim() == format!("/{DROPIN_REL}")),
        "vendor drop-in under /usr/lib/systemd/user must not be listed in conffiles:\n{conffiles}"
    );
}
