// SPDX-FileCopyrightText: 2026 David Däster <david@daester.net>
// SPDX-License-Identifier: GPL-3.0-or-later

//! The progress of a running backup or restore: stored on its active run, shown in the tray and
//! sent as `RunProgress`.

use crate::dbus_api::ActiveRunProgressDto;
use crate::dbus_server::emit_run_progress;
use crate::service::state::DaemonCore;
use kestic_core::model::RunId;
use kestic_core::sync::LockUnpoisoned;
use std::sync::Mutex;
use time::OffsetDateTime;
use zbus::Connection;

const IMMEDIATE_ERROR_LIMIT: u64 = 16;
const ERROR_PUBLISH_INTERVAL_MS: i128 = 250;

/// Whether a live stderr error update should be published right now (always for the first 16
/// errors, then paced at ≥ 250 ms via `Clock`).
pub(in crate::service) fn should_publish_error(
    errors: u64,
    last_published: Option<OffsetDateTime>,
    now: OffsetDateTime,
) -> bool {
    errors <= IMMEDIATE_ERROR_LIMIT
        || last_published
            .is_none_or(|last| (now - last).whole_milliseconds() >= ERROR_PUBLISH_INTERVAL_MS)
}

/// Lets `update` write the progress of the active run `run_id`, pushes the tray state and, once
/// the lock is released, sends `RunProgress`. Returns the progress, `None` when the run is no
/// longer active.
pub(in crate::service) fn publish_run_progress(
    shared: &Mutex<DaemonCore>,
    run_id: &RunId,
    conn: Option<&Connection>,
    update: impl FnOnce(&mut ActiveRunProgressDto),
) -> Option<ActiveRunProgressDto> {
    let progress = {
        let mut guard = shared.lock_unpoisoned();
        let progress = guard.claims.active_runs.get_mut(run_id).map(|entry| {
            update(&mut entry.progress);
            entry.progress.clone()
        });
        guard.push_tray_state();
        progress
    };
    if let (Some(conn), Some(progress)) = (conn, &progress) {
        emit_run_progress(conn, progress);
    }
    progress
}

#[cfg(test)]
mod tests;
