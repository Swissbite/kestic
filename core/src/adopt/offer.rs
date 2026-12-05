// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! What the page «Take Backups Over» says about one backup before it is taken over: a backup
//! another computer still runs should not be taken over by mistake, so a young snapshot of
//! another host warns.

use crate::clock::Clock;
use time::{Duration, OffsetDateTime};

/// A latest snapshot younger than this, from another host, means the other computer probably
/// still runs the backup.
pub const RECENT: Duration = Duration::days(7);

/// Whether taking over a backup whose newest snapshot was written at `latest_time` by
/// `latest_hostname` warns that the other computer should stop running it: the snapshot is
/// younger than [`RECENT`] by `clock` (a time ahead of the clock counts as young) and its host
/// is not `this_hostname` (an unknown host counts as another one). Without a time there is
/// nothing to judge, so no warning.
pub fn adoption_warning(
    latest_time: Option<OffsetDateTime>,
    latest_hostname: Option<&str>,
    this_hostname: &str,
    clock: &dyn Clock,
) -> bool {
    let Some(latest) = latest_time else {
        return false;
    };
    let other_host = latest_hostname.is_none_or(|host| host.is_empty() || host != this_hostname);
    other_host && clock.now_utc() - latest < RECENT
}

#[cfg(test)]
mod tests;
