// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! D-Bus single-instance lock for the Kestic daemon.
//!
//! Claims the session bus name `net.daester.Kestic` with `DO_NOT_QUEUE` and
//! without `ALLOW_REPLACEMENT` or `REPLACE_EXISTING` so a second daemon
//! immediately observes `NameExists` / `AlreadyRunning` and exits cleanly.

use crate::dbus_api::KESTIC_OBJECT_PATH;
use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::object_server::Interface;
use zbus::{Connection, block_on};

/// Result of attempting to acquire the daemon single-instance bus lock.
pub(crate) enum InstanceAcquire {
    /// This process owns the bus name and must keep [`SingleInstanceLock`] alive.
    Acquired(SingleInstanceLock),
    /// Another daemon instance already holds the bus name.
    AlreadyRunning,
}

/// Guard holding the D-Bus session connection and well-known bus name.
pub(crate) struct SingleInstanceLock {
    conn: Connection,
}

impl SingleInstanceLock {
    /// Attempts to acquire `bus_name` serving a caller-provided D-Bus interface object at [`KESTIC_OBJECT_PATH`].
    pub(crate) fn acquire_with_interface<I>(
        bus_name: &str,
        service: I,
    ) -> zbus::Result<InstanceAcquire>
    where
        I: Interface,
    {
        let bus_name = bus_name.to_string();
        block_on(async move {
            let conn = zbus::connection::Builder::session()
                .serve_at(KESTIC_OBJECT_PATH, service)
                .build()
                .await?;

            match conn
                .request_name_with_flags(bus_name.as_str(), RequestNameFlags::DO_NOT_QUEUE)
                .await
            {
                Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) => {
                    Ok(InstanceAcquire::Acquired(Self { conn }))
                }
                Ok(RequestNameReply::Exists | RequestNameReply::InQueue)
                | Err(zbus::Error::NameTaken) => Ok(InstanceAcquire::AlreadyRunning),
                Err(err) => Err(err),
            }
        })
    }

    /// Reference to the underlying D-Bus session connection.
    pub(crate) fn connection(&self) -> &Connection {
        &self.conn
    }
}
