// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! Shared SFTP test daemon rig and host-key trust helpers for `daemon/tests/it/`.

use super::m3::{M3Daemon, M3DaemonOpts, ResticVariant, ResticWrapper, spawn_m3_daemon};
use kestic_core::clock::FakeClock;
use kestic_core::model::{Destination, DestinationKind};
use kestic_daemon::dbus_api::{BackendSecrets, ConnectionTestResultDto, HostKeyDto, KesticClient};
use kestic_i18n::codes::ConnectionTestCode;
use kestic_test_support::sftp_server::SftpServerGuard;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Local `sshd` server paired with an isolated on-request daemon configured with `ssh_config`.
pub struct SftpDaemonRig {
    pub daemon: M3Daemon,
    pub wrapper: ResticWrapper,
    pub server: SftpServerGuard,
    pub dir: PathBuf,
    pub clock: Option<Arc<FakeClock>>,
}

impl SftpDaemonRig {
    /// Starts an SFTP server and an on-request daemon using `variant` and a system clock.
    pub fn start(root: &Path, variant: &ResticVariant, base: &str) -> Self {
        Self::start_with_clock(root, variant, base, None)
    }

    /// Starts an SFTP server and an on-request daemon with an optional [`FakeClock`].
    pub fn start_with_clock(
        root: &Path,
        variant: &ResticVariant,
        base: &str,
        clock: Option<Arc<FakeClock>>,
    ) -> Self {
        let sub = variant.sub(base);
        let bus = variant.bus_name(base);
        let dir = root.join(&sub);
        let server = SftpServerGuard::start(&dir.join("sshd"));
        let wrapper = ResticWrapper::create(&dir.join("wrapper"), &variant.bin);
        let mut opts = M3DaemonOpts {
            ssh_config: Some(server.ssh_config.clone()),
            ..M3DaemonOpts::on_request(&sub, &bus, &wrapper.path)
        };
        if let Some(clock) = &clock {
            opts.clock = clock.clone();
        }
        let daemon = spawn_m3_daemon(root, opts);
        Self {
            daemon,
            wrapper,
            server,
            dir,
            clock,
        }
    }
}

/// Builds an SFTP [`Destination`] pointing at `127.0.0.1:<server.port>` with `path`.
pub fn sftp_destination(name: &str, server: &SftpServerGuard, path: &Path) -> Destination {
    sftp_destination_at(name, "127.0.0.1", server, path)
}

/// Builds an SFTP [`Destination`] pointing at `<host>:<server.port>` with `path`.
pub fn sftp_destination_at(
    name: &str,
    host: &str,
    server: &SftpServerGuard,
    path: &Path,
) -> Destination {
    Destination::new(
        name,
        DestinationKind::Sftp {
            host: host.to_string(),
            port: server.port,
            user: server.user.clone(),
            path: path.to_string_lossy().into_owned(),
        },
    )
    .expect("SFTP destination")
}

/// Tests `dest` with `mode`, asserts `UnknownHostKey`, confirms the offered key via
/// `TrustHostKey`, and returns the offered [`HostKeyDto`].
pub fn trust_sftp_host_key(client: &KesticClient, dest: &Destination, mode: &str) -> HostKeyDto {
    let tested = client
        .test_destination_connection(dest, mode, "", &BackendSecrets::default())
        .expect("TestDestinationConnection");
    assert_eq!(
        tested.error_kind,
        Some(ConnectionTestCode::UnknownHostKey),
        "expected unknown host key, got {tested:?}"
    );
    let key = *tested.host_key.expect("offered host key");
    client
        .trust_host_key(&key.host_key_id)
        .expect("TrustHostKey");
    key
}

/// Trusts `dest`'s host key if the connection test reports an unknown key; otherwise returns the
/// test result as-is (useful when looping across multiple restic variants sharing `known_hosts`
/// or when callers inspect the outcome).
pub fn trust_sftp_host_key_if_unknown(
    client: &KesticClient,
    dest: &Destination,
    mode: &str,
) -> ConnectionTestResultDto {
    let tested = client
        .test_destination_connection(dest, mode, "", &BackendSecrets::default())
        .expect("TestDestinationConnection");
    if tested.error_kind == Some(ConnectionTestCode::UnknownHostKey) {
        let key = tested.host_key.as_ref().expect("offered host key");
        client
            .trust_host_key(&key.host_key_id)
            .expect("TrustHostKey");
    }
    tested
}
