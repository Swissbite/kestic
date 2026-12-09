// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Private session bus for tests: a `dbus-daemon` without service activation, bus names for
//! test daemons and a wait for a bus name to get an owner.

use crate::wait::wait_until_within;
use std::process::{Child, Command, Stdio};
use std::time::Duration;

/// Configuration of the private session bus (no service activation, so nothing on the host is
/// started on demand).
const PRIVATE_SESSION_BUS_CONFIG: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/fixtures/private-session-bus.xml"
);

/// Private `dbus-daemon --session --fork` instance (no service activation) killed on `Drop`.
pub struct PrivateDbusGuard {
    pub address: String,
    pub pid: u32,
}

impl PrivateDbusGuard {
    pub fn start() -> Self {
        Self::spawn(None)
    }

    /// A private session bus at `address` (`unix:path=…`), so a test can stop it and start a new
    /// one where its clients look for the bus. A socket file left by a bus that was stopped is
    /// removed first.
    pub fn start_at(address: &str) -> Self {
        if let Some(path) = address.strip_prefix("unix:path=") {
            let _ = std::fs::remove_file(path);
        }
        Self::spawn(Some(address))
    }

    fn spawn(address: Option<&str>) -> Self {
        let mut cmd = Command::new("dbus-daemon");
        cmd.arg(format!("--config-file={}", PRIVATE_SESSION_BUS_CONFIG));
        if let Some(address) = address {
            cmd.arg(format!("--address={address}"));
        }
        let out = cmd
            .args(["--fork", "--print-address=1", "--print-pid=1"])
            .stdin(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .expect("spawn private dbus-daemon");
        assert!(
            out.status.success(),
            "dbus-daemon failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let stdout = String::from_utf8(out.stdout).expect("utf8 dbus-daemon output");
        let mut lines = stdout.lines();
        let address = lines
            .next()
            .expect("dbus-daemon address line")
            .trim()
            .to_string();
        let pid: u32 = lines
            .next()
            .expect("dbus-daemon pid line")
            .trim()
            .parse()
            .expect("parse dbus-daemon pid");
        Self { address, pid }
    }
}

impl Drop for PrivateDbusGuard {
    fn drop(&mut self) {
        let _ = Command::new("kill")
            .args(["-TERM", &self.pid.to_string()])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

/// Whether `name` has an owner on the bus at `address`.
fn name_has_owner(address: &str, name: &str) -> zbus::Result<bool> {
    zbus::block_on(async {
        let conn = zbus::connection::Builder::address(address).build().await?;
        let proxy = zbus::fdo::DBusProxy::new(&conn).await?;
        let bus_name = zbus::names::BusName::try_from(name)?;
        proxy
            .name_has_owner(bus_name)
            .await
            .map_err(zbus::Error::from)
    })
}

/// Waits until `name` has an owner on the bus at `address`; panics when `owner` exits first or
/// `timeout` passes.
pub(crate) fn wait_for_name_owner(address: &str, name: &str, owner: &mut Child, timeout: Duration) {
    wait_until_within(timeout, &format!("D-Bus owner `{name}`"), || {
        if let Some(status) = owner.try_wait().expect("try_wait bus name owner") {
            panic!("process expected to own `{name}` exited early with {status}");
        }
        matches!(name_has_owner(address, name), Ok(true))
    });
}

/// The well-known bus name `net.daester.Kestic.<base><suffix>` of a test daemon, so daemons of
/// one test (one per restic version, say) never collide. Characters a bus name element does not
/// allow in `suffix` become `_`.
pub fn test_bus_name(base: &str, suffix: &str) -> String {
    let suffix: String = suffix
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    format!("net.daester.Kestic.{base}{suffix}")
}
